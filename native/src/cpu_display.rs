//! A recorded CPU frame. The tree paints into a [`CpuRecorder`] instead of the
//! rasterizer; comparing two recordings gives the region whose pixels can differ
//! ([`damage`]), and [`DisplayList::replay`] rasterizes any region of a frame. The
//! CPU renderer redraws only that region of its retained frame.
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use vello::{
    kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Stroke, Vec2},
    peniko::{Color, Fill, FontData, ImageData},
};
use vello_cpu::{
    Image as CpuImage, ImageSource as CpuImageSource, Pixmap, RenderContext, Resources,
};

use crate::glass::cpu::GlassMask;
use crate::glass::{GlassCall, GlassPlan};
use crate::paint::display_list::{self, DisplayItem, ItemPaint, ItemShape};
mod glyph_blit;
mod occlusion;
mod replay;
mod scroll;
mod shadow_slices;
pub(crate) use glyph_blit::{GlyphBlits, GlyphMasks};
pub(crate) use scroll::{ScrollBlit, merge_regions, scroll_damage};

use crate::paint::{
    CpuCachedImage, EVERYWHERE, GlassParams, GradientGeometry, PaintGlyph, PaintGradient,
    PaintTarget, cached_cpu_pixmap, device, run_bounds, stroke_bounds,
};

/// Hashing for damage and span reuse (the shape itself lives in `paint::display_list`).
impl ItemShape {
    fn hash(&self, hasher: &mut DefaultHasher) {
        match self {
            ItemShape::Rect(rect) => {
                0u8.hash(hasher);
                hash_rect(hasher, *rect);
            }
            ItemShape::RoundedRect(rounded) => {
                1u8.hash(hasher);
                hash_rect(hasher, rounded.rect());
                let radii = rounded.radii();
                for value in [
                    radii.top_left,
                    radii.top_right,
                    radii.bottom_right,
                    radii.bottom_left,
                ] {
                    value.to_bits().hash(hasher);
                }
            }
            ItemShape::Path(path) => {
                2u8.hash(hasher);
                hash_path(hasher, path);
            }
            ItemShape::Circle(circle) => {
                3u8.hash(hasher);
                for value in [circle.center.x, circle.center.y, circle.radius] {
                    value.to_bits().hash(hasher);
                }
            }
            ItemShape::Line(line) => {
                4u8.hash(hasher);
                for value in [line.p0.x, line.p0.y, line.p1.x, line.p1.y] {
                    value.to_bits().hash(hasher);
                }
            }
        }
    }
}

struct Recorded {
    op: DisplayItem<'static>,
    hash: u64,
    /// `hash` without the scroll of the outermost scroll container the op is in (see
    /// `ScrollGroup`): equal for content that only scrolled. `hash` elsewhere.
    content: u64,
    /// Device pixels the op can change. For a layer: its shape and everything inside it.
    bounds: Rect,
}

#[derive(Default)]
pub(crate) struct DisplayList {
    /// Shared with the frames that reuse them (see `CpuRecorder::cache_begin`).
    ops: Vec<Arc<Recorded>>,
    /// Spans of `ops` a painter recorded under a key, for the next frame to reuse.
    spans: SpanMap,
    /// The frame's glass boxes in paint order, and the op of the first one.
    glass: Vec<GlassCall>,
    first_glass: usize,
    /// The glass boxes the frame is captured again before (`glass::captures`), each as its
    /// index in `glass` and its op; the first box first.
    glass_captures: smallvec::SmallVec<[(usize, usize); 1]>,
    /// With more than one glass box, the op of each.
    glass_ops: crate::glass::Few<usize>,
    /// The masks that hold glass boxes, each with the indices in `glass` of those it holds.
    glass_masks: Vec<(std::ops::Range<usize>, GlassMask)>,
    /// The glass boxes inside clips, each as its index in `glass` and the ops of its clips.
    glass_clips: Vec<(usize, Vec<usize>)>,
    /// The outermost scroll containers' content, in paint order.
    scroll_groups: Vec<ScrollGroup>,
}

/// A scroll container's content (`PaintTarget::scroll_begin`): its ops are recorded where
/// they show, and their `content` hashes as if unscrolled.
#[derive(Clone, Debug)]
struct ScrollGroup {
    key: u64,
    /// Device rect the content shows in.
    clip: Rect,
    /// Its scroll, in whole device pixels.
    offset: Vec2,
    ops: std::ops::Range<usize>,
}

/// A scroll container open while recording.
struct OpenScroll {
    key: u64,
    clip: Rect,
    offset: Vec2,
    start: usize,
}

impl DisplayList {
    /// Recorded commands.
    pub(crate) fn len(&self) -> usize {
        self.ops.len()
    }

    /// The frame's items in paint order.
    pub(crate) fn items(&self) -> impl Iterator<Item = &DisplayItem<'static>> {
        self.ops.iter().map(|recorded| &recorded.op)
    }

    /// The items as stable text, one per line (see `paint::display_list`): what tests
    /// assert and `TARVE_DUMP_DISPLAY_LIST` prints.
    pub(crate) fn snapshot(&self) -> String {
        display_list::snapshot(self.items())
    }
}

/// Recorded spans by key, with the scroll their ops were moved by (they are reused only
/// where it is the same). Keys are hashes already: they index the table as they are.
type SpanMap = crate::paint::KeyMap<(std::ops::Range<usize>, Vec2)>;

/// A glass surface shaded from a capture after the frame's first (glass/cpu.rs): drawn where
/// its first box (glass call `call`) is painted, inside the layers around it, from premultiplied
/// pixels over whole device pixels `rect`.
pub(crate) struct GlassImage {
    pub call: usize,
    pub rect: Rect,
    pub pixmap: Arc<Pixmap>,
}

/// Device pixels the shape of layer `op` lets through (a layer clips to its shape).
fn layer_shape(op: &DisplayItem<'_>) -> Rect {
    match op {
        DisplayItem::PushClip {
            transform, path, ..
        }
        | DisplayItem::PushOpacity {
            transform, path, ..
        } => device(*transform, path.bez().bounding_box()),
        DisplayItem::PushMask {
            transform, path, ..
        } => device(*transform, path.bounding_box()),
        _ => EVERYWHERE,
    }
}

/// What the ops between the first and the last glass box (`glass_ops`) paint, for
/// `glass::captures`: each op cut to the layers around it (content scrolled out of a viewport
/// paints nothing), the gradient a mask is made of left out.
fn painted_between(ops: &[Arc<Recorded>], glass_ops: &[usize]) -> crate::glass::Painted {
    let (start, end) = (glass_ops[0], glass_ops[glass_ops.len() - 1]);
    let mut shapes: crate::glass::Few<Rect> = crate::glass::Few::new();
    let push = |shapes: &mut crate::glass::Few<Rect>, op: &DisplayItem<'_>| {
        let shape = layer_shape(op);
        shapes.push(shapes.last().map_or(shape, |outer| outer.intersect(shape)));
    };
    // The layers open at the first glass box.
    let mut index = 0;
    while index < start {
        if let DisplayItem::PushClip { close, .. }
        | DisplayItem::PushOpacity { close, .. }
        | DisplayItem::PushMask { close, .. } = &ops[index].op
        {
            if index + close < start {
                index += close + 1;
                continue;
            }
            push(&mut shapes, &ops[index].op);
        }
        index += 1;
    }
    let mut painted = crate::glass::Painted::default();
    let mut calls = 1;
    let mut index = start + 1;
    while index < end {
        let op = &ops[index];
        index += 1;
        match &op.op {
            DisplayItem::PushClip { .. } | DisplayItem::PushOpacity { .. } => {
                push(&mut shapes, &op.op);
            }
            DisplayItem::PushMask { close, .. } => index += close,
            DisplayItem::Pop => {
                shapes.pop();
            }
            DisplayItem::Glass { .. } => calls += 1,
            _ => painted.add(
                calls,
                shapes
                    .last()
                    .map_or(op.bounds, |shape| shape.intersect(op.bounds)),
            ),
        }
    }
    painted
}

/// A clip's device pixels when it is an axis-aligned rectangle on whole pixels: every pixel is
/// wholly in or out, so clipping each draw paints what a clip layer paints.
fn pixel_clip(transform: Affine, path: &ItemShape) -> Option<Rect> {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    if b != 0.0 || c != 0.0 || a == 0.0 || d == 0.0 {
        return None;
    }
    let local = match path {
        ItemShape::Rect(rect) => *rect,
        ItemShape::Path(path) => path_rect(path)?,
        _ => return None,
    };
    let rect = transform.transform_rect_bbox(local);
    let snapped = rect.round();
    [
        (rect.x0, snapped.x0),
        (rect.y0, snapped.y0),
        (rect.x1, snapped.x1),
        (rect.y1, snapped.y1),
    ]
    .iter()
    .all(|(value, whole)| (value - whole).abs() <= 1e-6)
    .then_some(snapped)
}

/// The rectangle a path outlines once along its sides (`Rect::to_path`, a rounded rect without
/// radii), if it is one.
fn path_rect(path: &BezPath) -> Option<Rect> {
    let elements = path.elements();
    let (&PathEl::MoveTo(start), rest) = elements.split_first()? else {
        return None;
    };
    let rest = match rest.split_last() {
        Some((PathEl::ClosePath, rest)) => rest,
        _ => rest,
    };
    let segment = |element: &PathEl| -> Option<([Point; 3], usize)> {
        match *element {
            PathEl::LineTo(p) => Some(([p, p, p], 1)),
            PathEl::QuadTo(a, p) => Some(([a, p, p], 2)),
            PathEl::CurveTo(a, b, p) => Some(([a, b, p], 3)),
            PathEl::MoveTo(_) | PathEl::ClosePath => None,
        }
    };
    let mut bounds = Rect::from_points(start, start);
    for element in rest {
        let (points, count) = segment(element)?;
        for point in &points[..count] {
            bounds = bounds.union_pt(*point);
        }
    }
    let corner =
        |p: Point| (p.x == bounds.x0 || p.x == bounds.x1) && (p.y == bounds.y0 || p.y == bounds.y1);
    if !corner(start) {
        return None;
    }
    let mut last = start;
    let mut twice_area = 0.0;
    for element in rest {
        let (points, count) = segment(element)?;
        let points = &points[..count];
        let along = points.iter().all(|p| p.y == last.y) || points.iter().all(|p| p.x == last.x);
        if !along || !points.iter().all(|p| corner(*p)) {
            return None;
        }
        let end = points[count - 1];
        twice_area += last.x * end.y - end.x * last.y;
        last = end;
    }
    if last.x != start.x && last.y != start.y {
        return None;
    }
    twice_area += last.x * start.y - start.x * last.y;
    // Once around: a walk back and forth, or twice around, encloses something else.
    ((twice_area.abs() / 2.0 - bounds.area()).abs() <= 1e-9 * bounds.area().max(1.0))
        .then_some(bounds)
}

/// The whole-pixel rectangle clips open at an op: their intersection while only such clips
/// are open, `None` inside any other clip, opacity or mask.
#[derive(Default)]
struct PixelClips(Vec<Option<Rect>>);

impl PixelClips {
    /// Follows a push or a pop; false for any other op.
    fn step(&mut self, op: &DisplayItem<'_>) -> bool {
        match op {
            DisplayItem::PushClip {
                transform, path, ..
            } => {
                let clip = self
                    .current()
                    .zip(pixel_clip(*transform, path))
                    .map(|(outer, clip)| outer.intersect(clip));
                self.0.push(clip);
            }
            DisplayItem::PushOpacity { .. } | DisplayItem::PushMask { .. } => self.0.push(None),
            DisplayItem::Pop => {
                self.0.pop();
            }
            _ => return false,
        }
        true
    }

    fn current(&self) -> Option<Rect> {
        self.0.last().copied().unwrap_or(Some(EVERYWHERE))
    }
}

fn hash_affine(hasher: &mut DefaultHasher, transform: Affine) {
    for value in transform.as_coeffs() {
        value.to_bits().hash(hasher);
    }
}

fn hash_color(hasher: &mut DefaultHasher, color: Color) {
    for value in color.components {
        value.to_bits().hash(hasher);
    }
}

fn hash_rect(hasher: &mut DefaultHasher, rect: Rect) {
    for value in [rect.x0, rect.y0, rect.x1, rect.y1] {
        value.to_bits().hash(hasher);
    }
}

fn hash_stroke(hasher: &mut DefaultHasher, stroke: &Stroke) {
    let Stroke {
        width,
        join,
        miter_limit,
        start_cap,
        end_cap,
        dash_pattern,
        dash_offset,
    } = stroke;
    (
        width.to_bits(),
        miter_limit.to_bits(),
        dash_offset.to_bits(),
    )
        .hash(hasher);
    (*join as u8, *start_cap as u8, *end_cap as u8).hash(hasher);
    dash_pattern.len().hash(hasher);
    for dash in dash_pattern {
        dash.to_bits().hash(hasher);
    }
}

fn hash_gradient(hasher: &mut DefaultHasher, gradient: &PaintGradient) {
    let PaintGradient {
        geometry,
        stops,
        repeat,
    } = gradient;
    match *geometry {
        GradientGeometry::Linear { start, end } => {
            0u8.hash(hasher);
            for value in [start.x, start.y, end.x, end.y] {
                value.to_bits().hash(hasher);
            }
        }
        GradientGeometry::Radial {
            center,
            radius_x,
            radius_y,
            start,
            end,
        } => {
            1u8.hash(hasher);
            for value in [center.x, center.y, radius_x, radius_y, start, end] {
                value.to_bits().hash(hasher);
            }
        }
        GradientGeometry::Conic {
            center,
            from,
            start,
            end,
        } => {
            2u8.hash(hasher);
            for value in [center.x, center.y, from, start, end] {
                value.to_bits().hash(hasher);
            }
        }
    }
    stops.len().hash(hasher);
    for (offset, color) in stops {
        offset.to_bits().hash(hasher);
        hash_color(hasher, *color);
    }
    repeat.hash(hasher);
}

fn hash_glass(hasher: &mut DefaultHasher, call: &GlassCall) {
    let GlassCall {
        center,
        half,
        radius,
        tint,
        opacity,
        params,
        colors,
        merge,
        blend,
    } = call;
    for value in center
        .iter()
        .chain(half)
        .chain([radius])
        .chain(tint)
        .chain([opacity])
        .chain(params)
        .chain(colors.rows.iter().flatten())
        .chain([&colors.shown])
        .chain([blend])
    {
        value.to_bits().hash(hasher);
    }
    colors.pre.hash(hasher);
    merge.hash(hasher);
}

fn hash_path(hasher: &mut DefaultHasher, path: &BezPath) {
    for element in path.elements() {
        let points: &[vello::kurbo::Point] = match element {
            PathEl::MoveTo(p) => {
                0u8.hash(hasher);
                std::slice::from_ref(p)
            }
            PathEl::LineTo(p) => {
                1u8.hash(hasher);
                std::slice::from_ref(p)
            }
            PathEl::QuadTo(a, b) => {
                2u8.hash(hasher);
                a.x.to_bits().hash(hasher);
                a.y.to_bits().hash(hasher);
                std::slice::from_ref(b)
            }
            PathEl::CurveTo(a, b, c) => {
                3u8.hash(hasher);
                for p in [a, b] {
                    p.x.to_bits().hash(hasher);
                    p.y.to_bits().hash(hasher);
                }
                std::slice::from_ref(c)
            }
            PathEl::ClosePath => {
                4u8.hash(hasher);
                &[]
            }
        };
        for p in points {
            p.x.to_bits().hash(hasher);
            p.y.to_bits().hash(hasher);
        }
    }
}

/// Records paint commands for one frame.
pub(crate) struct CpuRecorder<'a> {
    ops: Vec<Arc<Recorded>>,
    open: Vec<usize>,
    /// The last frame, whose spans this one may reuse.
    previous: Option<&'a DisplayList>,
    spans: SpanMap,
    /// Spans being recorded: key and first op.
    recording: Vec<(u64, usize)>,
    /// One past the last op that cannot be reused (an image, a glass box): spans holding it
    /// are not kept.
    tainted: usize,
    images: &'a mut HashMap<String, CpuCachedImage>,
    used_images: HashSet<String>,
    glass: Vec<GlassCall>,
    /// The glass boxes recorded before each open mask, and the masks that hold some.
    masks: Vec<usize>,
    glass_masks: Vec<(std::ops::Range<usize>, GlassMask)>,
    glass_clips: Vec<(usize, Vec<usize>)>,
    /// Opacity of the open layers (a fading merged glass shape shrinks away).
    opacity: Vec<f32>,
    /// Scroll containers open, outermost first, and the outermost ones recorded.
    scrolls: Vec<OpenScroll>,
    scroll_groups: Vec<ScrollGroup>,
}

impl<'a> CpuRecorder<'a> {
    #[cfg(test)]
    pub(crate) fn new(images: &'a mut HashMap<String, CpuCachedImage>) -> Self {
        Self::after(images, None)
    }

    /// A recorder for the frame after `previous`: sized for as many ops, and reusing its
    /// spans whose keys come again.
    pub(crate) fn after(
        images: &'a mut HashMap<String, CpuCachedImage>,
        previous: Option<&'a DisplayList>,
    ) -> Self {
        Self {
            ops: Vec::with_capacity(previous.map_or(0, DisplayList::len)),
            open: Vec::new(),
            previous,
            spans: SpanMap::with_capacity_and_hasher(
                previous.map_or(0, |previous| previous.spans.len()),
                Default::default(),
            ),
            recording: Vec::new(),
            tainted: 0,
            images,
            used_images: HashSet::new(),
            glass: Vec::new(),
            masks: Vec::new(),
            glass_masks: Vec::new(),
            glass_clips: Vec::new(),
            opacity: Vec::new(),
            scrolls: Vec::new(),
            scroll_groups: Vec::new(),
        }
    }

    /// The scroll the open scroll containers move their content by.
    fn scrolled(&self) -> Vec2 {
        self.scrolls
            .iter()
            .fold(Vec2::ZERO, |all, scroll| all + scroll.offset)
    }

    /// `transform` as recorded (moved by the open scroll containers) and as hashed (moved
    /// by all but the outermost one, whose scroll `push` mixes into `hash` only).
    fn mapped(&self, transform: Affine) -> (Affine, Affine) {
        let Some(outer) = self.scrolls.first() else {
            return (transform, transform);
        };
        let all = self.scrolled();
        (
            Affine::translate(-all) * transform,
            Affine::translate(-(all - outer.offset)) * transform,
        )
    }

    fn push(&mut self, op: DisplayItem<'static>, hasher: DefaultHasher, bounds: Rect) {
        let content = hasher.finish();
        let hash = match self.scrolls.first() {
            Some(outer) => {
                let mut hasher = DefaultHasher::new();
                (content, outer.offset.x.to_bits(), outer.offset.y.to_bits()).hash(&mut hasher);
                hasher.finish()
            }
            None => content,
        };
        self.ops.push(Arc::new(Recorded {
            op,
            hash,
            content,
            bounds,
        }));
    }

    pub(crate) fn finish(mut self) -> DisplayList {
        // A layer left open by the painter still closes at the end of the frame.
        while !self.open.is_empty() {
            self.pop_layer();
        }
        while !self.scrolls.is_empty() {
            self.scroll_end();
        }
        self.images.retain(|key, _| self.used_images.contains(key));
        let first_glass = self
            .ops
            .iter()
            .position(|op| matches!(op.op, DisplayItem::Glass { .. }))
            .unwrap_or(self.ops.len());
        let (glass_captures, glass_ops) = if self.glass.len() > 1 {
            let glass_ops: crate::glass::Few<usize> = (first_glass..)
                .zip(&self.ops[first_glass..])
                .filter(|(_, op)| matches!(op.op, DisplayItem::Glass { .. }))
                .map(|(index, _)| index)
                .collect();
            let painted = painted_between(&self.ops, &glass_ops);
            let captures = crate::glass::captures(&self.glass, |from, to, area| {
                painted.reaches(from, to, area)
            });
            let captures = captures
                .into_iter()
                .zip(&glass_ops)
                .enumerate()
                .filter(|(_, (captured, _))| *captured)
                .map(|(call, (_, &op))| (call, op))
                .collect();
            (captures, glass_ops)
        } else if first_glass < self.ops.len() {
            (
                smallvec::smallvec![(0, first_glass)],
                crate::glass::Few::new(),
            )
        } else {
            (smallvec::SmallVec::new(), crate::glass::Few::new())
        };
        DisplayList {
            ops: self.ops,
            spans: self.spans,
            glass: self.glass,
            first_glass,
            glass_captures,
            glass_ops,
            glass_masks: self.glass_masks,
            glass_clips: self.glass_clips,
            scroll_groups: self.scroll_groups,
        }
    }

    fn push_layer(&mut self, op: DisplayItem<'static>, hasher: DefaultHasher, bounds: Rect) {
        let alpha = match &op {
            DisplayItem::PushOpacity { alpha, .. } => *alpha,
            _ => 1.0,
        };
        self.opacity
            .push(self.opacity.last().copied().unwrap_or(1.0) * alpha);
        self.open.push(self.ops.len());
        self.push(op, hasher, bounds);
    }

    /// `image` drawn from `pixmap`, which holds its pixels.
    fn image(&mut self, key: &str, image: &ImageData, pixmap: Arc<Pixmap>, transform: Affine) {
        let (transform, hashed) = self.mapped(transform);
        let transform = crate::paint::snap_unit_image(transform);
        self.cache_taint();
        let mut hasher = DefaultHasher::new();
        7u8.hash(&mut hasher);
        key.hash(&mut hasher);
        (image.data.id(), image.width, image.height).hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        let bounds = device(
            transform,
            Rect::new(0.0, 0.0, f64::from(image.width), f64::from(image.height)),
        );
        self.push(
            DisplayItem::Image {
                transform,
                pixmap,
                width: image.width,
                height: image.height,
            },
            hasher,
            bounds,
        );
    }
}

impl PaintTarget for CpuRecorder<'_> {
    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S) {
        let (transform, hashed) = self.mapped(transform);
        let path = ItemShape::of(shape);
        let mut hasher = DefaultHasher::new();
        (0u8, fill as u8).hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        hash_color(&mut hasher, color);
        path.hash(&mut hasher);
        let bounds = device(transform, shape.bounding_box());
        self.push(
            DisplayItem::Fill {
                rule: fill,
                transform,
                paint: ItemPaint::Solid(color),
                path,
            },
            hasher,
            bounds,
        );
    }

    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        let (transform, hashed) = self.mapped(transform);
        let path = ItemShape::of(shape);
        let (brush, brush_transform) = gradient.brush();
        let mut hasher = DefaultHasher::new();
        1u8.hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        hash_gradient(&mut hasher, gradient);
        path.hash(&mut hasher);
        let bounds = device(transform, shape.bounding_box());
        self.push(
            DisplayItem::Fill {
                rule: Fill::NonZero,
                transform,
                paint: ItemPaint::Gradient(brush, brush_transform),
                path,
            },
            hasher,
            bounds,
        );
    }

    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S) {
        let (transform, hashed) = self.mapped(transform);
        let path = shape.to_path(0.1);
        let mut hasher = DefaultHasher::new();
        2u8.hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        hash_color(&mut hasher, color);
        hash_stroke(&mut hasher, stroke);
        hash_path(&mut hasher, &path);
        let bounds = stroke_bounds(stroke, transform, shape.bounding_box());
        self.push(
            DisplayItem::Stroke {
                stroke: stroke.clone(),
                transform,
                color,
                path: ItemShape::Path(path),
            },
            hasher,
            bounds,
        );
    }

    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S) {
        let (transform, hashed) = self.mapped(transform);
        let path = shape.to_path(0.1);
        let mut hasher = DefaultHasher::new();
        (3u8, fill as u8).hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        hash_path(&mut hasher, &path);
        let bounds = device(transform, shape.bounding_box());
        self.push_layer(
            DisplayItem::PushClip {
                rule: fill,
                transform,
                path: ItemShape::Path(path),
                close: 0,
            },
            hasher,
            bounds,
        );
    }

    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, shape: &S) {
        let (transform, hashed) = self.mapped(transform);
        let path = shape.to_path(0.1);
        let alpha = alpha.clamp(0.0, 1.0);
        let mut hasher = DefaultHasher::new();
        4u8.hash(&mut hasher);
        alpha.to_bits().hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        hash_path(&mut hasher, &path);
        let bounds = device(transform, shape.bounding_box());
        self.push_layer(
            DisplayItem::PushOpacity {
                alpha,
                transform,
                path: ItemShape::Path(path),
                close: 0,
            },
            hasher,
            bounds,
        );
    }

    fn push_mask(&mut self, transform: Affine, rect: Rect, _mask: &PaintGradient) {
        self.masks.push(self.glass.len());
        self.push_opacity(1.0, transform, &rect);
    }

    fn pop_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        let (stored, hashed) = self.mapped(transform);
        if let Some(start) = self.masks.pop()
            && start < self.glass.len()
        {
            crate::glass::isolate_masked(&mut self.glass[start..], start);
            self.glass_masks
                .push((start..self.glass.len(), GlassMask::new(stored, rect, mask)));
        }
        let path = rect.to_path(0.1);
        let mut hasher = DefaultHasher::new();
        11u8.hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        hash_path(&mut hasher, &path);
        let bounds = device(stored, rect);
        self.push_layer(
            DisplayItem::PushMask {
                transform: stored,
                path,
                close: 0,
            },
            hasher,
            bounds,
        );
        self.fill_gradient(transform, mask, &rect);
        self.pop_layer();
        self.pop_layer();
    }

    fn pop_layer(&mut self) {
        let Some(start) = self.open.pop() else { return };
        self.opacity.pop();
        let close = self.ops.len() - start;
        // A layer clips and fades what it holds: changing it changes all of that.
        let extent = self.ops[start..]
            .iter()
            .fold(self.ops[start].bounds, |all, op| all.union(op.bounds));
        // Pushed while this layer was open, so not shared yet.
        let layer = Arc::get_mut(&mut self.ops[start]).expect("an open layer is not shared");
        layer.bounds = extent;
        match &mut layer.op {
            DisplayItem::PushClip { close: end, .. }
            | DisplayItem::PushOpacity { close: end, .. }
            | DisplayItem::PushMask { close: end, .. } => *end = close,
            _ => {}
        }
        let mut hasher = DefaultHasher::new();
        5u8.hash(&mut hasher);
        self.push(DisplayItem::Pop, hasher, Rect::ZERO);
    }

    #[allow(clippy::too_many_arguments)]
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
        let (transform, hashed) = self.mapped(transform);
        let mut hasher = DefaultHasher::new();
        6u8.hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        hash_rect(&mut hasher, area);
        hash_rect(&mut hasher, rect);
        hash_color(&mut hasher, color);
        (radius.to_bits(), std_dev.to_bits(), invert).hash(&mut hasher);
        let bounds = device(transform, area);
        self.push(
            DisplayItem::Shadow {
                transform,
                area,
                rect,
                color,
                radius,
                std_dev,
                invert,
            },
            hasher,
            bounds,
        );
    }

    fn cache_begin(&mut self, key: u64, reuse: bool) -> bool {
        let scrolled = self.scrolled();
        // Recorded ops sit where they showed: only a span moved by the same scroll fits.
        if reuse
            && let Some(previous) = self.previous
            && let Some((span, offset)) = previous.spans.get(&key)
            && *offset == scrolled
        {
            let start = self.ops.len();
            self.ops.extend(previous.ops[span.clone()].iter().cloned());
            // Scroll containers inside the span come along (they are outermost only outside
            // any open one), so the next frame still finds their content.
            if self.scrolls.is_empty() {
                for group in &previous.scroll_groups {
                    if group.ops.start >= span.start && group.ops.end <= span.end {
                        let mut group = group.clone();
                        group.ops = group.ops.start - span.start + start
                            ..group.ops.end - span.start + start;
                        self.scroll_groups.push(group);
                    }
                }
            }
            self.spans.insert(key, (start..self.ops.len(), scrolled));
            return true;
        }
        self.recording.push((key, self.ops.len()));
        false
    }

    fn cache_end(&mut self) {
        let Some((key, start)) = self.recording.pop() else {
            return;
        };
        // Only a span whose layers close inside it, with nothing that cannot be reused.
        let balanced = self.open.last().is_none_or(|open| *open < start);
        if balanced && self.tainted <= start {
            let scrolled = self.scrolled();
            self.spans.insert(key, (start..self.ops.len(), scrolled));
        }
    }

    fn scroll_begin(&mut self, key: u64, clip: Rect, offset: Vec2) -> bool {
        // `clip` is in the coordinates of the content around it: where it shows is moved by
        // the scroll containers already open.
        let clip = clip - self.scrolled();
        self.scrolls.push(OpenScroll {
            key,
            clip,
            offset,
            start: self.ops.len(),
        });
        true
    }

    fn scroll_end(&mut self) {
        let Some(scroll) = self.scrolls.pop() else {
            return;
        };
        if self.scrolls.is_empty() {
            self.scroll_groups.push(ScrollGroup {
                key: scroll.key,
                clip: scroll.clip,
                offset: scroll.offset,
                ops: scroll.start..self.ops.len(),
            });
        }
    }

    fn cache_taint(&mut self) {
        self.tainted = self.ops.len() + 1;
    }

    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine) {
        let Some(pixmap) = cached_cpu_pixmap(self.images, &mut self.used_images, key, image) else {
            self.cache_taint();
            return;
        };
        self.image(key, image, pixmap, transform);
    }

    fn draw_bitmap(
        &mut self,
        id: &str,
        frame: &crate::video::VideoFrame,
        pixmap: &Arc<Pixmap>,
        transform: Affine,
    ) {
        if let Some(pixels) = &frame.pixels {
            let transform = frame.pixel_transform(transform);
            self.image(&format!("video:{id}"), pixels, pixmap.clone(), transform);
        }
    }

    fn glass(
        &mut self,
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        glass: &GlassParams,
    ) {
        let (transform, _) = self.mapped(transform);
        self.cache_taint();
        let opacity = self.opacity.last().copied().unwrap_or(1.0);
        let Some(call) = GlassCall::new(transform, rect, radius, tint, glass, opacity) else {
            return;
        };
        let mut hasher = DefaultHasher::new();
        11u8.hash(&mut hasher);
        hash_glass(&mut hasher, &call);
        // glass/cpu.rs composites the glass outside the layers: it applies their clips itself.
        let clips: Vec<usize> = self
            .open
            .iter()
            .copied()
            .filter(|&index| matches!(self.ops[index].op, DisplayItem::PushClip { .. }))
            .collect();
        if !clips.is_empty() {
            self.glass_clips.push((self.glass.len(), clips));
        }
        let reach = call.reach();
        self.glass.push(call.clone());
        // A glass box shows what lies around it: it changes wherever its backdrop can.
        self.push(DisplayItem::Glass { call }, hasher, reach);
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
        let (transform, hashed) = self.mapped(transform);
        if glyphs.is_empty() {
            return;
        }
        let mut hasher = DefaultHasher::new();
        8u8.hash(&mut hasher);
        (font.data.id(), font.index, font_size.to_bits()).hash(&mut hasher);
        normalized_coords.hash(&mut hasher);
        hash_affine(&mut hasher, hashed);
        hash_color(&mut hasher, color);
        let (mut x0, mut y0, mut x1, mut y1) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for glyph in glyphs {
            (glyph.id, glyph.x.to_bits(), glyph.y.to_bits()).hash(&mut hasher);
            x0 = x0.min(f64::from(glyph.x));
            x1 = x1.max(f64::from(glyph.x));
            y0 = y0.min(f64::from(glyph.y));
            y1 = y1.max(f64::from(glyph.y));
        }
        let bounds = run_bounds(transform, font_size, [x0, y0, x1, y1]);
        self.push(
            DisplayItem::Glyphs {
                font: std::borrow::Cow::Owned(font.clone()),
                size: font_size,
                coords: std::borrow::Cow::Owned(normalized_coords.to_vec()),
                transform,
                color,
                glyphs: std::borrow::Cow::Owned(glyphs.to_vec()),
            },
            hasher,
            bounds,
        );
    }
}

/// Box shadows rasterized once, reused while they stay where they are. A blurred
/// shadow costs a Gaussian per pixel of its area; a static one is drawn again
/// whenever the frame around it redraws. A shadow is cached the second frame it
/// appears unchanged, so a moving one (new every frame) never pays for a copy.
pub(crate) struct ShadowCache {
    context: RenderContext,
    entries: HashMap<u64, CachedShadow>,
    /// Prototypes of sliced shadows (`shadow_slices.rs`), by look.
    slices: HashMap<u64, shadow_slices::ShadowSlices>,
    seen: HashMap<u64, u64>,
    frame: u64,
    bytes: usize,
}

struct CachedShadow {
    pixmap: Arc<Pixmap>,
    x: f64,
    y: f64,
    used: u64,
}

/// The working set it may add; enough for the static shadows of a busy window.
const SHADOW_CACHE_BYTES: usize = 8 * 1024 * 1024;
const SHADOW_MAX_SIDE: f64 = 4096.0;

impl ShadowCache {
    pub(crate) fn new() -> Self {
        Self {
            context: crate::paint::single_threaded_context(1, 1),
            entries: HashMap::new(),
            slices: HashMap::new(),
            seen: HashMap::new(),
            frame: 0,
            bytes: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn cached_bytes(&self) -> (usize, usize) {
        (self.bytes, self.entries.len())
    }

    /// Call once per presented frame: ages entries and forgets shadows not seen lately.
    pub(crate) fn next_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        self.seen.retain(|_, last| frame - *last <= 2);
        let mut bytes = self.bytes;
        self.entries.retain(|_, entry| {
            let keep = frame - entry.used <= 120;
            if !keep {
                bytes -= entry.pixmap.width() as usize * entry.pixmap.height() as usize * 4;
            }
            keep
        });
        self.slices.retain(|_, entry| {
            let keep = frame - entry.used <= 120;
            if !keep {
                bytes -= entry.bytes();
            }
            keep
        });
        self.bytes = bytes;
    }

    /// Drops the least recently used images until `size` more bytes fit the budget.
    fn make_room(&mut self, size: usize) {
        while self.bytes + size > SHADOW_CACHE_BYTES {
            let oldest_image = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, entry)| (*key, entry.used));
            let oldest_slices = self
                .slices
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, entry)| (*key, entry.used));
            match (oldest_image, oldest_slices) {
                (Some((key, used)), slices) if slices.is_none_or(|(_, other)| used <= other) => {
                    if let Some(entry) = self.entries.remove(&key) {
                        self.bytes -=
                            entry.pixmap.width() as usize * entry.pixmap.height() as usize * 4;
                    }
                }
                (_, Some((key, _))) => {
                    if let Some(entry) = self.slices.remove(&key) {
                        self.bytes -= entry.bytes();
                    }
                }
                _ => break,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn get(
        &mut self,
        key: u64,
        resources: &mut Resources,
        transform: Affine,
        area: Rect,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        invert: bool,
    ) -> Option<(Arc<Pixmap>, f64, f64)> {
        let frame = self.frame;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.used = frame;
            return Some((entry.pixmap.clone(), entry.x, entry.y));
        }
        // First sighting: draw directly and remember it; a second one caches it.
        let previous = self.seen.insert(key, frame);
        if previous.is_none_or(|last| last == frame) {
            return None;
        }
        let bounds = transform.transform_rect_bbox(area);
        let (x, y) = (bounds.x0.floor(), bounds.y0.floor());
        let (width, height) = (bounds.x1.ceil() - x, bounds.y1.ceil() - y);
        if !(width >= 1.0 && height >= 1.0 && width <= SHADOW_MAX_SIDE && height <= SHADOW_MAX_SIDE)
        {
            return None;
        }
        let size = width as usize * height as usize * 4;
        if size > SHADOW_CACHE_BYTES / 4 {
            return None;
        }
        self.make_room(size);
        self.context.reset_and_resize(width as u16, height as u16);
        self.context.set_fill_rule(Fill::NonZero);
        self.context
            .set_transform(Affine::translate((-x, -y)) * transform);
        self.context.push_clip_layer(&area.to_path(0.1));
        self.context.set_paint(color);
        crate::paint::fill_box_shadow(
            &mut self.context,
            &area,
            &rect,
            radius as f32,
            std_dev as f32,
            invert,
        );
        self.context.pop_layer();
        self.context.flush();
        let mut pixmap = Pixmap::new(width as u16, height as u16);
        self.context.render(&mut pixmap, resources);
        let pixmap = Arc::new(pixmap);
        self.bytes += size;
        self.entries.insert(
            key,
            CachedShadow {
                pixmap: pixmap.clone(),
                x,
                y,
                used: frame,
            },
        );
        Some((pixmap, x, y))
    }
}

/// The device-pixel rects whose pixels can differ between two frames (`merge_regions` joins
/// them); empty when the frames paint the same. Ops are matched by content: one that appears,
/// disappears or changes damages where it was and where it is, and one that changes stacking
/// order damages where it is.
pub(crate) fn damage(previous: &DisplayList, next: &DisplayList) -> Vec<Rect> {
    let mut rects = Vec::new();
    damage_into(previous, next, |_| true, |_| true, &mut rects);
    glyph_blit::grow_to_glyph_runs(next, &mut rects);
    rects.retain(|r| r.area() > 0.0);
    if rects.is_empty() || next.first_glass == next.ops.len() {
        return rects;
    }
    // A glass box shows what changed under or around it. With the same glass boxes, only a
    // change to the ops before the capture it is shaded from (glass/cpu.rs) reaches it: what is
    // painted over it (a slider on a glass card) keeps its damage small.
    let same = previous.glass == next.glass;
    let mut under = (!same)
        .then(|| rects.iter().copied().reduce(|a, r| a.union(r)))
        .flatten();
    // The captures (an op in each frame) the changes in `under` were found before, and the glass
    // boxes found to change.
    let mut window = None;
    let mut changed: Option<Rect> = None;
    let mut call = 0;
    for op in &next.ops {
        if !matches!(op.op, DisplayItem::Glass { .. }) {
            continue;
        }
        if same {
            let captured = (previous.capture_before(call), next.capture_before(call));
            if window != Some(captured) {
                window = Some(captured);
                let mut found = Vec::new();
                damage_into(
                    previous,
                    next,
                    |index| index < captured.0,
                    |index| index < captured.1,
                    &mut found,
                );
                under = found
                    .into_iter()
                    .filter(|r| r.area() > 0.0)
                    .reduce(|a, r| a.union(r));
            }
        }
        call += 1;
        let Some(reached) = under.into_iter().chain(changed).reduce(|a, r| a.union(r)) else {
            continue;
        };
        if op.bounds.intersect(reached).area() > 0.0 {
            changed = Some(changed.map_or(op.bounds, |all| all.union(op.bounds)));
            rects.push(op.bounds);
        }
    }
    rects
}

/// Op indices by hash, each hash's handed out in ascending order (a queue per hash).
struct HashQueues {
    heads: crate::paint::KeyMap<usize>,
    /// Per index from `base`: the next one under the same hash (`usize::MAX`: none).
    next: Vec<usize>,
    base: usize,
}

impl HashQueues {
    /// The indices of `range` that `keep` keeps, under their `hash`.
    fn new(
        range: std::ops::Range<usize>,
        keep: impl Fn(usize) -> bool,
        hash: impl Fn(usize) -> u64,
    ) -> Self {
        let mut heads =
            crate::paint::KeyMap::with_capacity_and_hasher(range.len(), Default::default());
        let mut next = vec![usize::MAX; range.len()];
        for index in range.clone().rev() {
            if keep(index) {
                next[index - range.start] = heads.insert(hash(index), index).unwrap_or(usize::MAX);
            }
        }
        Self {
            heads,
            next,
            base: range.start,
        }
    }

    /// The lowest index under `hash` not taken yet.
    fn take(&mut self, hash: u64) -> Option<usize> {
        let head = self.heads.get_mut(&hash)?;
        let index = *head;
        if index == usize::MAX {
            return None;
        }
        *head = self.next[index - self.base];
        Some(index)
    }
}

/// `damage` over the ops each frame keeps, as a list of the rects that differ.
fn damage_into(
    previous: &DisplayList,
    next: &DisplayList,
    keep_previous: impl Fn(usize) -> bool,
    keep_next: impl Fn(usize) -> bool,
    out: &mut Vec<Rect>,
) {
    let mut available = HashQueues::new(0..previous.ops.len(), &keep_previous, |index| {
        previous.ops[index].hash
    });
    let mut matched = vec![false; previous.ops.len()];
    let mut found_at = vec![None; next.ops.len()];
    let mut last = None;
    for (index, op) in next.ops.iter().enumerate() {
        if !keep_next(index) {
            continue;
        }
        if let Some(found) = available.take(op.hash) {
            matched[found] = true;
            found_at[index] = Some(found);
            if last.is_some_and(|last| found < last) {
                out.push(op.bounds);
                out.push(previous.ops[found].bounds);
            }
            last = Some(last.map_or(found, |last: usize| last.max(found)));
        }
    }
    // Innermost first: a clip resized around one resized too still holds the same ops.
    let unmatched = out.len();
    for (index, op) in next.ops.iter().enumerate().rev() {
        if !keep_next(index) || found_at[index].is_some() {
            continue;
        }
        let resized = match &op.op {
            // The same ops in the same order, clipped to another box: only between the
            // two boxes' edges can a pixel change (a text that grows out of sight).
            DisplayItem::PushClip { close, .. } => found_at
                .get(index + 1)
                .copied()
                .flatten()
                .and_then(|first| first.checked_sub(1))
                .filter(|&clip| {
                    keep_previous(clip)
                        && !matched[clip]
                        && (1..=*close)
                            .all(|item| found_at.get(index + item) == Some(&Some(clip + item)))
                })
                .and_then(|clip| Some((clip, clip_change(&previous.ops[clip].op, &op.op)?))),
            _ => None,
        };
        match resized {
            Some((clip, change)) => {
                matched[clip] = true;
                found_at[index] = Some(clip);
                out.extend(change);
            }
            None => out.push(op.bounds),
        }
    }
    // In paint order, as the ops: a clip's rect ahead of what it holds is the one most ops
    // meet first (`glyph_blit::grow_to_glyph_runs`).
    out[unmatched..].reverse();
    for (index, op) in previous.ops.iter().enumerate() {
        if keep_previous(index) && !matched[index] {
            out.push(op.bounds);
        }
    }
}

/// Where two clips of the same ops paint differently when both are boxes of the same kind
/// (`pixel_clip`) under the same transform (scaled and moved, not turned): the strips between
/// their edges, the antialiased
/// pixel on either side included. None for any other pair.
fn clip_change(previous: &DisplayItem<'static>, next: &DisplayItem<'static>) -> Option<Vec<Rect>> {
    let (
        DisplayItem::PushClip {
            rule,
            transform,
            path,
            close,
        },
        DisplayItem::PushClip {
            rule: next_rule,
            transform: next_transform,
            path: next_path,
            close: next_close,
        },
    ) = (previous, next)
    else {
        return None;
    };
    let [_, b, c, _, _, _] = transform.as_coeffs();
    // Text inside a whole-pixel clip is drawn from cached masks, inside any other clip by the
    // rasterizer: a fraction of a pixel apart, so a clip that changes kind repaints it all.
    if rule != next_rule
        || transform != next_transform
        || close != next_close
        || b != 0.0
        || c != 0.0
        || pixel_clip(*transform, path).is_some() != pixel_clip(*transform, next_path).is_some()
    {
        return None;
    }
    let shape_rect = |shape: &ItemShape| match shape {
        ItemShape::Rect(rect) => Some(*rect),
        ItemShape::Path(path) => path_rect(path),
        _ => None,
    };
    let before = transform.transform_rect_bbox(shape_rect(path)?);
    let after = transform.transform_rect_bbox(shape_rect(next_path)?);
    let inside = before.intersect(after);
    if inside.area() <= 0.0 {
        return None;
    }
    let around = before.union(after);
    Some(
        [
            Rect::new(around.x0, around.y0, around.x1, inside.y0),
            Rect::new(around.x0, inside.y1, around.x1, around.y1),
            Rect::new(around.x0, inside.y0, inside.x0, inside.y1),
            Rect::new(inside.x1, inside.y0, around.x1, inside.y1),
        ]
        .into_iter()
        .filter(|strip| strip.area() > 0.0)
        .map(|strip| strip.inflate(1.0, 1.0))
        .collect(),
    )
}
