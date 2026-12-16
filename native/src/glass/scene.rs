//! The Vello side of glass: a probe that finds the frame's glass before it is painted, and a
//! target that paints the frame into its scene and, until its last glass capture, the
//! backdrop the glass is shaded from.
use super::GlassSurface;
use super::retained::{Moved, Retained, SceneCache, each_moved};
use super::{GlassCall, GlassPlan};
use crate::paint::{
    GlassParams, PaintGlyph, PaintGradient, PaintTarget, device, glyph_extent, run_bounds,
    stroke_bounds,
};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use vello::Scene;
use vello::kurbo::PathEl;
use vello::kurbo::{Affine, Point, Rect, RoundedRect, Shape, Stroke, Vec2};
use vello::low_level::vello_encoding::Encoding;
use vello::peniko::{
    Blob, Color, Fill, FontData, ImageAlphaType, ImageBrush, ImageData, ImageFormat,
};

/// The glass of a frame drawn by Vello: the backdrop scenes and what is shaded from them.
pub(crate) struct GlassFrame {
    pub plan: GlassPlan,
    /// The backdrops, in paint order (`glass::captures`).
    pub stages: Stages,
    /// The atlas as the frame scene draws it; the renderer supplies its pixels.
    pub image: ImageData,
}

/// One capture of the frame: what was painted before a glass box, earlier glass included, at
/// the plan's scale over its region, and the surfaces of the plan shaded from it.
pub(crate) struct GlassStage {
    pub base: Scene,
    pub surfaces: Range<usize>,
    /// Identifies what the surfaces read of `base`: an unchanged backdrop is not drawn and
    /// blurred again. With several captures, only what is painted inside their reach counts.
    pub hash: u64,
}

/// A frame's backdrops: one, without a heap allocation, unless glass needs more.
pub(crate) type Stages = smallvec::SmallVec<[GlassStage; 1]>;

/// Per capture of `plan` that a surface is shaded from (`captures`, per call; the first call's
/// alone when empty), the call it is taken before and those surfaces.
fn stages(plan: &GlassPlan, captures: &[bool]) -> smallvec::SmallVec<[(usize, Range<usize>); 1]> {
    let mut stages = smallvec::SmallVec::<[(usize, Range<usize>); 1]>::new();
    let mut capture = 0;
    for (call, surface) in plan.first_of.iter().enumerate() {
        if captures.get(call) == Some(&true) {
            capture = call;
        }
        let Some(surface) = *surface else {
            continue;
        };
        match stages.last_mut() {
            Some((at, surfaces)) if *at == capture => surfaces.end = surface + 1,
            _ => stages.push((capture, surface..surface + 1)),
        }
    }
    stages
}

fn hash_affine(hasher: &mut impl Hasher, transform: Affine) {
    for value in transform.as_coeffs() {
        value.to_bits().hash(hasher);
    }
}

fn hash_color(hasher: &mut impl Hasher, color: Color) {
    for value in color.components {
        value.to_bits().hash(hasher);
    }
}

/// What the glass of `surface` shows, shaded into its slot of the atlas.
fn hash_surface(hasher: &mut impl Hasher, surface: &GlassSurface) {
    for shape in &surface.shapes {
        shape.map(f32::to_bits).hash(hasher);
    }
    surface.tint.map(f32::to_bits).hash(hasher);
    surface.params.map(f32::to_bits).hash(hasher);
    [surface.blend, surface.opacity]
        .map(f32::to_bits)
        .hash(hasher);
    surface.merged.hash(hasher);
    for rect in [surface.bounds, surface.reach] {
        [rect.x0, rect.y0, rect.x1, rect.y1]
            .map(f64::to_bits)
            .hash(hasher);
    }
    surface.slot.hash(hasher);
}

fn hash_shape(hasher: &mut impl Hasher, shape: &impl Shape) {
    for element in shape.path_elements(0.1) {
        std::mem::discriminant(&element).hash(hasher);
        let points: &[vello::kurbo::Point] = match &element {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => &[*p],
            PathEl::QuadTo(a, b) => &[*a, *b],
            PathEl::CurveTo(a, b, c) => &[*a, *b, *c],
            PathEl::ClosePath => &[],
        };
        for p in points {
            p.x.to_bits().hash(hasher);
            p.y.to_bits().hash(hasher);
        }
    }
}

/// The atlas image of a size. Vello finds an image's pixels by its blob, so one blob per size
/// is reused from frame to frame.
fn atlas_image(width: u32, height: u32) -> ImageData {
    static LAST: std::sync::Mutex<Option<ImageData>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(image) = last.as_ref()
        && (image.width, image.height) == (width, height)
    {
        return image.clone();
    }
    let image = ImageData {
        data: Blob::new(std::sync::Arc::new([0_u8; 0])),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    };
    *last = Some(image.clone());
    image
}

/// The opacity of the layers around a paint call.
#[derive(Default)]
struct Opacity(Vec<f32>);

impl Opacity {
    fn current(&self) -> f32 {
        self.0.last().copied().unwrap_or(1.0)
    }
    fn push(&mut self, alpha: f32) {
        let next = self.current() * alpha;
        self.0.push(next);
    }
    fn pop(&mut self) {
        self.0.pop();
    }
}

/// Finds a frame's glass calls; paints nothing.
#[derive(Default)]
pub(crate) struct GlassProbe {
    pub calls: Vec<GlassCall>,
    opacity: Opacity,
    /// The calls found before each open mask.
    masks: Vec<usize>,
}

impl PaintTarget for GlassProbe {
    fn fill<S: Shape>(&mut self, _: Fill, _: Affine, _: Color, _: &S) {}
    fn fill_gradient<S: Shape>(&mut self, _: Affine, _: &PaintGradient, _: &S) {}
    fn stroke<S: Shape>(&mut self, _: &Stroke, _: Affine, _: Color, _: &S) {}
    fn fill_ring(&mut self, _: Affine, _: &RoundedRect, _: [f64; 4], _: Color) {}
    fn push_clip<S: Shape>(&mut self, _: Fill, _: Affine, _: &S) {
        self.opacity.push(1.0);
    }
    fn push_opacity<S: Shape>(&mut self, alpha: f32, _: Affine, _: &S) {
        self.opacity.push(alpha);
    }
    fn pop_layer(&mut self) {
        self.opacity.pop();
    }
    fn push_mask(&mut self, _: Affine, _: Rect, _: &PaintGradient) {
        self.opacity.push(1.0);
        self.masks.push(self.calls.len());
    }
    fn pop_mask(&mut self, _: Affine, _: Rect, _: &PaintGradient) {
        self.opacity.pop();
        if let Some(start) = self.masks.pop() {
            super::isolate_masked(&mut self.calls[start..], start);
        }
    }
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}
    fn draw_image(&mut self, _: &str, _: &ImageData, _: Affine) {}
    fn draw_video(&mut self, _: &str, _: &crate::video::VideoFrame, _: Affine) {}
    fn glass(
        &mut self,
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        glass: &GlassParams,
    ) {
        if let Some(call) =
            GlassCall::new(transform, rect, radius, tint, glass, self.opacity.current())
        {
            self.calls.push(call);
        }
    }
    fn draw_glyphs(
        &mut self,
        _: &FontData,
        _: f32,
        _: &[i16],
        _: Affine,
        _: Color,
        _: &[PaintGlyph],
    ) {
    }
}

/// Where a frame paints between its first and last glass boxes, for `glass::captures`: each
/// paint call's device pixels inside the layers around it (content scrolled out of a viewport
/// paints nothing), after the glass calls (as `GlassProbe` counts them) before it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct GlassPaint {
    calls: usize,
    painted: super::Painted,
    /// The device pixels the open layers let through, the innermost last.
    layers: super::Few<Rect>,
}

#[cfg(not(target_arch = "wasm32"))]
impl GlassPaint {
    fn add(&mut self, bounds: impl FnOnce() -> Rect) {
        if self.calls > 0 {
            let bounds = bounds();
            let shown = self
                .layers
                .last()
                .map_or(bounds, |layer| layer.intersect(bounds));
            self.painted.add(self.calls, shown);
        }
    }

    fn push(&mut self, shape: Rect) {
        let shown = self
            .layers
            .last()
            .map_or(shape, |outer| outer.intersect(shape));
        self.layers.push(shown);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl PaintTarget for GlassPaint {
    fn fill<S: Shape>(&mut self, _: Fill, transform: Affine, _: Color, shape: &S) {
        self.add(|| device(transform, shape.bounding_box()));
    }
    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, _: Color, shape: &S) {
        self.add(|| stroke_bounds(stroke, transform, shape.bounding_box()));
    }
    fn push_clip<S: Shape>(&mut self, _: Fill, transform: Affine, shape: &S) {
        self.push(device(transform, shape.bounding_box()));
    }
    fn push_opacity<S: Shape>(&mut self, _: f32, transform: Affine, shape: &S) {
        self.push(device(transform, shape.bounding_box()));
    }
    fn pop_layer(&mut self) {
        self.layers.pop();
    }
    fn box_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        _: Rect,
        _: Color,
        _: f64,
        _: f64,
        _: bool,
    ) {
        self.add(|| device(transform, area));
    }
    fn draw_image(&mut self, _: &str, image: &ImageData, transform: Affine) {
        let size = Rect::new(0.0, 0.0, f64::from(image.width), f64::from(image.height));
        self.add(|| device(transform, size));
    }
    fn glass(
        &mut self,
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        glass: &GlassParams,
    ) {
        if GlassCall::new(transform, rect, radius, tint, glass, 1.0).is_some() {
            self.calls += 1;
        }
    }
    fn draw_glyphs(
        &mut self,
        _: &FontData,
        font_size: f32,
        _: &[i16],
        transform: Affine,
        _: Color,
        glyphs: &[PaintGlyph],
    ) {
        if glyphs.is_empty() {
            return;
        }
        self.add(|| run_bounds(transform, font_size, glyph_extent(glyphs)));
    }
}

/// Paints the frame into `full` and, until its last glass capture, the backdrop into `base`.
pub(crate) struct GlassScene {
    full: Scene,
    plan: Option<GlassPlan>,
    base: Option<Scene>,
    base_transform: Affine,
    base_depth: usize,
    /// With one capture: what is painted into the backdrop.
    base_hash: std::hash::DefaultHasher,
    /// With several, per capture in paint order: the device pixels its surfaces read, and what
    /// is painted there before it.
    stage_hashes: Vec<(Rect, std::hash::DefaultHasher)>,
    /// With several, the device pixels each open layer lets through, the innermost last.
    layers: Vec<Rect>,
    /// The captures still to take, the next one last: the call each is taken before and the
    /// surfaces shaded from it.
    pending: smallvec::SmallVec<[(usize, Range<usize>); 1]>,
    stages: Stages,
    opacity: Opacity,
    /// Glass calls painted so far.
    pub calls: usize,
    /// Retained painting, without glass (`retained`).
    retained: Option<Box<Retained>>,
}

/// Runs `$body` with `$shape` bound to `$value`, moved by `$by` (a subtree's coordinates).
macro_rules! shaped {
    ($value:expr, $by:expr, $shape:ident => $body:expr) => {
        match $by {
            None => {
                let $shape = $value;
                $body
            }
            Some(by) => {
                let moved = Moved::new($value, by);
                each_moved!(moved, $shape => $body)
            }
        }
    };
}

impl GlassScene {
    /// A frame with the glass `plan` finds, captured before the calls `captures` marks
    /// (`glass::captures`; empty: before the first call alone).
    pub(crate) fn new(plan: Option<GlassPlan>, captures: &[bool]) -> Self {
        let base_transform = plan
            .as_ref()
            .map_or(Affine::IDENTITY, GlassPlan::backdrop_transform);
        let mut pending = plan
            .as_ref()
            .map(|plan| stages(plan, captures))
            .unwrap_or_default();
        let stage_hashes = match &plan {
            Some(plan) if pending.len() > 1 => pending
                .iter()
                .map(|(_, surfaces)| {
                    let reach = plan.surfaces[surfaces.clone()]
                        .iter()
                        .map(|surface| surface.reach)
                        .reduce(|all, reach| all.union(reach))
                        .unwrap_or(Rect::ZERO);
                    (reach, std::hash::DefaultHasher::new())
                })
                .collect(),
            _ => Vec::new(),
        };
        pending.reverse();
        Self {
            full: Scene::new(),
            base: plan.is_some().then(Scene::new),
            plan,
            base_transform,
            base_depth: 0,
            base_hash: std::hash::DefaultHasher::new(),
            stage_hashes,
            layers: Vec::new(),
            pending,
            stages: Stages::new(),
            opacity: Opacity::default(),
            calls: 0,
            retained: None,
        }
    }

    /// A frame without glass that reuses what `cache` recorded the frame before, encoded in
    /// `previous` (`PaintTarget::cache_begin_at`), painted at `scale` into the cache's spare
    /// scene.
    pub(crate) fn retained(mut cache: SceneCache, previous: Scene, scale: f64) -> Self {
        let full = std::mem::take(&mut cache.spare);
        let mut scene = Self {
            full,
            retained: Some(Box::new(Retained::new(cache, previous, scale))),
            ..Self::new(None, &[])
        };
        if let Some(retained) = &scene.retained {
            retained.reserve(scene.full.encoding_mut());
        }
        scene
    }

    /// The frame and what it recorded for the next one.
    pub(crate) fn finish_retained(self) -> (Scene, SceneCache) {
        let cache = self
            .retained
            .map(|retained| retained.finish(self.full.encoding()))
            .unwrap_or_default();
        (self.full, cache)
    }

    /// Paints with `paint(scene, transform, by)`. Inside a subtree that may move, in its
    /// coordinates: `by` moves a shape in `transform`'s space (`shaped`) into them, and what is
    /// encoded is placed at the subtree's origin (`Retained::place`).
    fn draw(
        &mut self,
        transform: Affine,
        shaped: bool,
        mut paint: impl FnMut(&mut Scene, Affine, Option<Vec2>),
    ) {
        let Some(retained) = self.retained.as_deref_mut() else {
            self.both(|scene, t| paint(scene, t * transform, None));
            return;
        };
        let encoding = self.full.encoding_mut();
        retained.sync(encoding);
        let Some(origin) = retained.frame() else {
            paint(&mut self.full, transform, None);
            return;
        };
        let (local, by) = retained.rebase(transform, origin, shaped);
        // Its own transform, placed after: one placed before is not the one it would share.
        encoding.flags |= Encoding::FORCE_NEXT_TRANSFORM;
        let marks = (
            encoding.transforms.len(),
            encoding.resources.glyph_runs.len(),
        );
        paint(&mut self.full, local, Some(by));
        retained.place(self.full.encoding_mut(), marks, origin);
    }

    fn taint(&mut self) {
        if let Some(retained) = self.retained.as_deref_mut() {
            retained.taint();
        }
    }

    pub(crate) fn finish(mut self) -> (Scene, Option<GlassFrame>) {
        // Captures whose glass never came take what was painted.
        self.capture(usize::MAX);
        let frame = match self.plan {
            Some(plan) if !self.stages.is_empty() => {
                let image = atlas_image(plan.atlas.0, plan.atlas.1);
                Some(GlassFrame {
                    plan,
                    stages: self.stages,
                    image,
                })
            }
            _ => None,
        };
        (self.full, frame)
    }

    /// Takes the captures due before glass call `index`: the backdrop as painted so far, its
    /// open layers closed. After the last one nothing more is painted into it.
    fn capture(&mut self, index: usize) {
        while let Some(&(at, _)) = self.pending.last()
            && at <= index
            && let Some(base) = &self.base
        {
            let Some((_, surfaces)) = self.pending.pop() else {
                return;
            };
            let base = if self.pending.is_empty() {
                self.close_base();
                self.base.take()
            } else {
                let mut taken = base.clone();
                for _ in 0..self.base_depth {
                    PaintTarget::pop_layer(&mut taken);
                }
                Some(taken)
            };
            let hash = match self.stage_hashes.get(self.stages.len()) {
                Some((_, hasher)) => hasher.finish(),
                None => self.base_hash.finish(),
            };
            if let Some(base) = base {
                self.stages.push(GlassStage {
                    base,
                    surfaces,
                    hash,
                });
            }
        }
    }

    fn close_base(&mut self) {
        if let Some(base) = &mut self.base {
            for _ in 0..self.base_depth {
                PaintTarget::pop_layer(base);
            }
            self.base_depth = 0;
        }
    }

    /// Hashes what is about to be painted into the backdrop: with several captures, into those
    /// still to take whose surfaces read device pixels `bounds`.
    fn note(
        &mut self,
        tag: u8,
        bounds: impl FnOnce() -> Rect,
        hash: impl FnOnce(&mut std::hash::DefaultHasher),
    ) {
        if self.base.is_none() {
            return;
        }
        if self.stage_hashes.is_empty() {
            tag.hash(&mut self.base_hash);
            hash(&mut self.base_hash);
            return;
        }
        // Cut to the layers around it: content a clip or mask hides from a later surface does
        // not count for it, and turning that clip or mask on or off changes what does.
        let bounds = match self.layers.last() {
            Some(layer) => layer.intersect(bounds()),
            None => bounds(),
        };
        let pending = &mut self.stage_hashes[self.stages.len()..];
        let reaches = |reach: &Rect| reach.intersect(bounds).area() > 0.0;
        if !pending.iter().any(|(reach, _)| reaches(reach)) {
            return;
        }
        let mut op = std::hash::DefaultHasher::new();
        tag.hash(&mut op);
        hash(&mut op);
        let op = op.finish();
        for (reach, hasher) in pending {
            if reaches(reach) {
                op.hash(hasher);
            }
        }
    }

    /// Notes a layer pushed with device pixels `shape`.
    fn note_push(
        &mut self,
        tag: u8,
        shape: impl FnOnce() -> Rect,
        hash: impl FnOnce(&mut std::hash::DefaultHasher),
    ) {
        if self.stage_hashes.is_empty() {
            self.note(tag, || Rect::ZERO, hash);
            return;
        }
        let shape = shape();
        // As `note` cuts the layer's own push to the layers around it.
        self.note(tag, || shape, hash);
        let shown = self
            .layers
            .last()
            .map_or(shape, |outer| outer.intersect(shape));
        self.layers.push(shown);
    }

    /// Notes the innermost layer popped.
    fn note_pop(&mut self, tag: u8) {
        let shape = self.layers.pop().unwrap_or(Rect::ZERO);
        self.note(tag, || shape, |_| {});
    }

    /// Runs `paint` on the frame and, while the backdrop is open, on it under its transform.
    fn both(&mut self, mut paint: impl FnMut(&mut Scene, Affine)) {
        paint(&mut self.full, Affine::IDENTITY);
        if let Some(base) = &mut self.base {
            paint(base, self.base_transform);
        }
    }
}

impl PaintTarget for GlassScene {
    fn cache_begin_at(&mut self, key: u64, reuse: bool, origin: Point, movable: bool) -> bool {
        let layers = self.opacity.0.len();
        self.retained.as_deref_mut().is_some_and(|retained| {
            retained.begin(
                self.full.encoding_mut(),
                (key, reuse, origin, movable),
                layers,
            )
        })
    }
    fn moves_spans(&self) -> bool {
        self.retained.is_some()
    }
    fn cache_end(&mut self) {
        let layers = self.opacity.0.len();
        if let Some(retained) = self.retained.as_deref_mut() {
            retained.end(self.full.encoding_mut(), layers);
        }
    }
    fn cache_taint(&mut self) {
        self.taint();
    }
    fn cache_pin(&mut self) {
        if let Some(retained) = self.retained.as_deref_mut() {
            retained.pin();
        }
    }
    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S) {
        let bounds = || device(transform, shape.bounding_box());
        self.note(1, bounds, |h| {
            (fill as u8).hash(h);
            hash_affine(h, transform);
            hash_color(h, color);
            hash_shape(h, shape);
        });
        self.draw(transform, true, |scene, t, by| {
            shaped!(shape, by, s => PaintTarget::fill(scene, fill, t, color, s));
        });
    }
    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        let bounds = || device(transform, shape.bounding_box());
        self.note(2, bounds, |h| {
            hash_affine(h, transform);
            format!("{gradient:?}").hash(h);
            hash_shape(h, shape);
        });
        self.draw(transform, true, |scene, t, by| {
            let moved;
            let gradient = match by {
                Some(by) => {
                    moved = gradient.translated(by);
                    &moved
                }
                None => gradient,
            };
            shaped!(shape, by, s => PaintTarget::fill_gradient(scene, t, gradient, s));
        });
    }
    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S) {
        let bounds = || stroke_bounds(stroke, transform, shape.bounding_box());
        self.note(3, bounds, |h| {
            stroke.width.to_bits().hash(h);
            hash_affine(h, transform);
            hash_color(h, color);
            hash_shape(h, shape);
        });
        self.draw(transform, true, |scene, t, by| {
            shaped!(shape, by, s => PaintTarget::stroke(scene, stroke, t, color, s));
        });
    }
    fn fill_ring(
        &mut self,
        transform: Affine,
        outer: &RoundedRect,
        widths: [f64; 4],
        color: Color,
    ) {
        let bounds = || device(transform, outer.bounding_box());
        self.note(4, bounds, |h| {
            hash_affine(h, transform);
            hash_shape(h, outer);
            widths.map(f64::to_bits).hash(h);
            hash_color(h, color);
        });
        self.draw(transform, true, |scene, t, by| {
            let outer = *outer + by.unwrap_or_default();
            PaintTarget::fill_ring(scene, t, &outer, widths, color);
        });
    }
    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S) {
        self.opacity.push(1.0);
        if self.base.is_some() {
            self.base_depth += 1;
        }
        let shape_bounds = || device(transform, shape.bounding_box());
        self.note_push(5, shape_bounds, |h| {
            (fill as u8).hash(h);
            hash_affine(h, transform);
            hash_shape(h, shape);
        });
        self.draw(transform, true, |scene, t, by| {
            shaped!(shape, by, s => PaintTarget::push_clip(scene, fill, t, s));
        });
    }
    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, shape: &S) {
        self.opacity.push(alpha);
        if self.base.is_some() {
            self.base_depth += 1;
        }
        let shape_bounds = || device(transform, shape.bounding_box());
        self.note_push(6, shape_bounds, |h| {
            alpha.to_bits().hash(h);
            hash_affine(h, transform);
            hash_shape(h, shape);
        });
        self.draw(transform, true, |scene, t, by| {
            shaped!(shape, by, s => PaintTarget::push_opacity(scene, alpha, t, s));
        });
    }
    fn pop_layer(&mut self) {
        self.opacity.pop();
        if self.base.is_some() {
            self.base_depth = self.base_depth.saturating_sub(1);
        }
        self.note_pop(7);
        self.both(|scene, _| PaintTarget::pop_layer(scene));
    }
    fn push_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.opacity.push(1.0);
        if self.base.is_some() {
            self.base_depth += 1;
        }
        self.note_push(
            15,
            || device(transform, rect),
            |h| {
                hash_affine(h, transform);
                hash_shape(h, &rect);
                format!("{mask:?}").hash(h);
            },
        );
        self.draw(transform, true, |scene, t, by| match by {
            Some(by) => PaintTarget::push_mask(scene, t, rect + by, &mask.translated(by)),
            None => PaintTarget::push_mask(scene, t, rect, mask),
        });
    }
    fn pop_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.opacity.pop();
        if self.base.is_some() {
            self.base_depth = self.base_depth.saturating_sub(1);
        }
        self.note_pop(16);
        self.draw(transform, true, |scene, t, by| match by {
            Some(by) => PaintTarget::pop_mask(scene, t, rect + by, &mask.translated(by)),
            None => PaintTarget::pop_mask(scene, t, rect, mask),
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
        self.note(
            8,
            || device(transform, area),
            |h| {
                hash_affine(h, transform);
                hash_shape(h, &area);
                hash_shape(h, &rect);
                hash_color(h, color);
                [radius, std_dev].map(f64::to_bits).hash(h);
                invert.hash(h);
            },
        );
        self.draw(transform, true, |scene, t, by| {
            let by = by.unwrap_or_default();
            PaintTarget::box_shadow(
                scene,
                t,
                area + by,
                rect + by,
                color,
                radius,
                std_dev,
                invert,
            );
        });
    }
    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine) {
        let size = Rect::new(0.0, 0.0, f64::from(image.width), f64::from(image.height));
        self.note(
            9,
            || device(transform, size),
            |h| {
                key.hash(h);
                image.data.id().hash(h);
                hash_affine(h, transform);
            },
        );
        self.taint();
        self.draw(transform, false, |scene, t, _| {
            PaintTarget::draw_image(scene, key, image, t);
        });
    }
    fn draw_video(&mut self, id: &str, frame: &crate::video::VideoFrame, transform: Affine) {
        // Each new picture (a video's, a canvas bitmap's) comes with new pixels: the backdrop
        // is drawn again for it, and not while it stays.
        let bounds = || {
            frame.pixels.as_ref().map_or(Rect::ZERO, |pixels| {
                let size = Rect::new(0.0, 0.0, f64::from(pixels.width), f64::from(pixels.height));
                device(frame.pixel_transform(transform), size)
            })
        };
        self.note(10, bounds, |h| {
            id.hash(h);
            frame.generation.hash(h);
            frame.pixels.as_ref().map(|pixels| pixels.data.id()).hash(h);
            hash_affine(h, transform);
        });
        self.taint();
        self.draw(transform, false, |scene, t, _| {
            PaintTarget::draw_video(scene, id, frame, t);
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
        let bounds = || run_bounds(transform, font_size, glyph_extent(glyphs));
        self.note(11, bounds, |h| {
            font.data.id().hash(h);
            font.index.hash(h);
            font_size.to_bits().hash(h);
            normalized_coords.hash(h);
            hash_affine(h, transform);
            hash_color(h, color);
            for glyph in glyphs {
                (glyph.id, glyph.x.to_bits(), glyph.y.to_bits()).hash(h);
            }
        });
        self.draw(transform, false, |scene, t, _| {
            PaintTarget::draw_glyphs(scene, font, font_size, normalized_coords, t, color, glyphs);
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
        let index = self.calls;
        self.calls += 1;
        self.capture(index);
        let call = GlassCall::new(transform, rect, radius, tint, glass, self.opacity.current());
        let Some(plan) = &self.plan else {
            // The frame is painted again with its glass (`paint_scene`).
            self.taint();
            self.draw(transform, true, |scene, t, by| {
                let rect = rect + by.unwrap_or_default();
                PaintTarget::glass(scene, t, rect, radius, tint, glass);
            });
            return;
        };
        if call.is_none() {
            return;
        }
        // The probe saw the same calls in the same order; an index past them paints the tint.
        let Some(entry) = plan.first_of.get(index) else {
            PaintTarget::glass(&mut self.full, transform, rect, radius, tint, glass);
            return;
        };
        let Some(surface) = entry.map(|s| &plan.surfaces[s]) else {
            return;
        };
        let image = atlas_image(plan.atlas.0, plan.atlas.1);
        let slot = Rect::new(
            f64::from(surface.slot[0]),
            f64::from(surface.slot[1]),
            f64::from(surface.slot[2]),
            f64::from(surface.slot[3]),
        );
        let to_device = surface.atlas_transform(plan.k);
        let area = to_device
            .transform_rect_bbox(slot)
            .intersect(surface.bounds);
        let s0 = surface.shapes[0];
        let brush = ImageBrush::new(image);
        let shape = RoundedRect::new(
            f64::from(s0[0] - s0[2]),
            f64::from(s0[1] - s0[3]),
            f64::from(s0[0] + s0[2]),
            f64::from(s0[1] + s0[3]),
            f64::from(s0[4]),
        );
        let merged = surface.merged;
        // A later backdrop shows this glass as shaded from the capture before it.
        let shaded = (self.base.is_some() && !self.stage_hashes.is_empty()).then(|| {
            let mut hasher = std::hash::DefaultHasher::new();
            self.stages.last().map(|stage| stage.hash).hash(&mut hasher);
            hash_surface(&mut hasher, surface);
            hasher.finish()
        });
        if let Some(shaded) = shaded {
            let drawn = if merged { area } else { shape.bounding_box() };
            self.note(17, || device(Affine::IDENTITY, drawn), |h| shaded.hash(h));
        }
        // Into the backdrop too while a later capture takes it: later glass shows this one.
        if merged {
            self.both(|scene, t| scene.fill(Fill::NonZero, t, &brush, Some(to_device), &area));
        } else {
            self.both(|scene, t| scene.fill(Fill::NonZero, t, &brush, Some(to_device), &shape));
        }
    }
}

/// Paints `tree` into `scene`, a Vello scene, with its glass, from its display items. `scene`
/// holds what the last call painted into it (or anything else, which is then not reused).
/// `seen` remembers whether the last frame had glass. Without, each item is encoded as it is
/// made, and subtrees that did not change, or only moved, add what the last such frame encoded
/// (`SceneCache`); with (or when glass turns up unannounced, painting the frame again), the
/// frame is recorded once, its glass found in the list and the scene encoded from it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn paint_scene(
    tree: &mut crate::tree::Tree,
    scale: f64,
    size: (u32, u32),
    seen: &mut bool,
    scene: &mut Scene,
) -> Option<GlassFrame> {
    use crate::paint::display_list::{ItemList, stream};
    // TARVE_GLASS=0 (Android: `setprop debug.tarve.glass 0`) paints glass as its tint only.
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let off = *OFF.get_or_init(|| std::env::var_os("TARVE_GLASS").is_some_and(|v| v == "0"));
    if !*seen || off {
        let previous = std::mem::take(scene);
        let cache = std::mem::take(&mut tree.scene_cache).valid_for(tree.paints, &previous);
        let mut target = GlassScene::retained(cache, previous, scale);
        tree.paint(scale, &mut stream(&mut target));
        if target.calls == 0 || off {
            *seen = target.calls > 0;
            let (full, mut cache) = target.finish_retained();
            cache.painted = Some(tree.paints);
            tree.scene_cache = cache;
            *scene = full;
            return None;
        }
    }
    let mut recorder = ItemList::recorder();
    tree.paint(scale, &mut recorder);
    let list = recorder.finish();
    let mut probe = GlassProbe::default();
    list.replay_into(&mut probe);
    *seen = !probe.calls.is_empty();
    let plan = super::plan(&probe.calls, size, super::gpu_scale(scale));
    // With one glass box the frame is captured before it alone.
    let captures = if plan.is_some() && probe.calls.len() > 1 {
        let mut painted = GlassPaint::default();
        list.replay_between_glass(&mut painted);
        super::captures(&probe.calls, |from, to, area| {
            painted.painted.reaches(from, to, area)
        })
    } else {
        super::Few::new()
    };
    let mut target = GlassScene::new(plan, &captures);
    list.replay_into(&mut target);
    let (full, frame) = target.finish();
    *scene = full;
    frame
}

/// A frame without glass painted with nothing retained, each item encoded as it is made (the
/// reference benchmarks measure retained painting against).
#[cfg(test)]
pub(crate) fn paint_scene_unretained(tree: &mut crate::tree::Tree, scale: f64) -> Scene {
    let mut target = GlassScene::new(None, &[]);
    tree.paint(scale, &mut crate::paint::display_list::stream(&mut target));
    target.finish().0
}
