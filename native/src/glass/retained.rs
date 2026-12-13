//! Retained painting on Vello (`PaintTarget::cache_begin_at`): a subtree adds the encoding it
//! recorded the last frame instead of painting again, also when it only moved.
//!
//! What a subtree records is a range of the frame's encoding. Inside a subtree that may move
//! (one whose paint the clip does not cut), every shape is encoded in the coordinates of its
//! box and every transform as `translate(origin) * local`, the local transform kept beside the
//! encoding: a moved subtree is its range copied with each transform made again from its local
//! one and the new origin, the same arithmetic a fresh paint does, so the two are equal.
use crate::paint::KeyMap;
use vello::Scene;
use vello::kurbo::{Affine, BezPath, Circle, Line, PathEl, Point, Rect, RoundedRect, Shape, Vec2};
use vello::low_level::vello_encoding::{Encoding, Patch, Transform};

/// Where each stream of an encoding stood.
#[derive(Clone, Copy, Default, PartialEq)]
struct Offsets {
    path_tags: usize,
    path_data: usize,
    draw_tags: usize,
    draw_data: usize,
    transforms: usize,
    styles: usize,
    patches: usize,
    color_stops: usize,
    glyphs: usize,
    glyph_runs: usize,
    coords: usize,
    n_paths: u32,
    n_path_segments: u32,
    n_clips: u32,
}

impl Offsets {
    fn of(encoding: &Encoding) -> Self {
        let resources = &encoding.resources;
        Self {
            path_tags: encoding.path_tags.len(),
            path_data: encoding.path_data.len(),
            draw_tags: encoding.draw_tags.len(),
            draw_data: encoding.draw_data.len(),
            transforms: encoding.transforms.len(),
            styles: encoding.styles.len(),
            patches: resources.patches.len(),
            color_stops: resources.color_stops.len(),
            glyphs: resources.glyphs.len(),
            glyph_runs: resources.glyph_runs.len(),
            coords: resources.normalized_coords.len(),
            n_paths: encoding.n_paths,
            n_path_segments: encoding.n_path_segments,
            n_clips: encoding.n_clips,
        }
    }
}

/// A transform (or glyph run transform) of the frame: painted inside a subtree that may move,
/// whose box started at `origin`, it is `translate(origin * scale) * local`.
#[derive(Clone, Copy)]
struct Placed {
    local: Transform,
    origin: Option<Point>,
}

/// What a subtree recorded: its range of the encoding, where its box started, and whether it
/// may be added elsewhere.
#[derive(Clone, Copy)]
struct Span {
    start: Offsets,
    end: Offsets,
    origin: Point,
    movable: bool,
    /// It holds paint that depends on where it is (`pin`): what holds it cannot move either.
    pinned: bool,
}

/// What one frame recorded, kept for the next (`Tree::scene_cache`). The frame's scene itself
/// stays with the caller of `paint_scene`, which hands it back for the next frame to read.
#[derive(Default)]
pub(crate) struct SceneCache {
    /// `Tree::paints` once the frame was painted: another paint in between (another target)
    /// leaves the tree's changes since this frame unknown.
    pub(super) painted: Option<u64>,
    /// Where each stream of the frame's encoding ended, to know its scene again.
    end: Offsets,
    /// The scene of the frame before, emptied: the next frame is painted into it.
    pub(super) spare: Scene,
    transforms: Vec<Placed>,
    runs: Vec<Placed>,
    spans: KeyMap<Span>,
    /// Subtrees the frame added from the one before: in place and moved.
    #[cfg(test)]
    pub(crate) reused: (usize, usize),
}

impl SceneCache {
    /// Bytes of picture the cache holds on to.
    #[cfg(test)]
    pub(crate) fn image_bytes(&self) -> usize {
        self.spare
            .encoding()
            .resources
            .patches
            .iter()
            .map(|patch| match patch {
                Patch::Image { image, .. } => image.data.data().len(),
                _ => 0,
            })
            .sum()
    }

    /// Room the cache keeps for the encoding's streams.
    #[cfg(test)]
    pub(crate) fn encoded_bytes(&self) -> usize {
        let encoding = self.spare.encoding();
        encoding.path_tags.capacity()
            + 4 * (encoding.path_data.capacity()
                + encoding.draw_tags.capacity()
                + encoding.draw_data.capacity())
    }

    /// The cache, if it holds the frame `paints` painted last, encoded in `scene`.
    pub(super) fn valid_for(self, paints: u64, scene: &Scene) -> Self {
        if self.painted == Some(paints) && self.end == Offsets::of(scene.encoding()) {
            self
        } else {
            Self {
                spare: self.spare,
                ..Self::default()
            }
        }
    }
}

/// A subtree being recorded.
struct Open {
    key: u64,
    start: Offsets,
    origin: Point,
    movable: bool,
    /// What it paints is in its coordinates (it was movable when it began; `pin` may have
    /// made it unmovable since).
    framed: bool,
    pinned: bool,
    /// Something in it cannot be reused (`cache_taint`).
    tainted: bool,
    layers: usize,
}

/// The retained state of a frame being painted (`GlassScene::retained`).
pub(super) struct Retained {
    scale: f64,
    previous: SceneCache,
    /// The scene `previous` recorded.
    source: Scene,
    transforms: Vec<Placed>,
    runs: Vec<Placed>,
    spans: KeyMap<Span>,
    open: Vec<Open>,
    /// Origins of the open subtrees that may move: what is painted is encoded in the
    /// coordinates of the innermost.
    frames: Vec<Point>,
    #[cfg(test)]
    reused: (usize, usize),
}

/// `translate(origin * scale)`, as encoded.
fn placement(scale: f64, origin: Point) -> Transform {
    Transform::from_kurbo(&Affine::translate(origin.to_vec2() * scale))
}

/// A shape moved into a subtree's coordinates, of the type it was.
pub(super) enum Moved {
    Rect(Rect),
    RoundedRect(RoundedRect),
    Circle(Circle),
    Line(Line),
    Path(BezPath),
}

/// `value` on a grid of 2^-16 px. A path the painter built where its box was carries that
/// position's rounding (1e-13 px); moved into the box's coordinates and snapped, it is the same
/// wherever the box was, and still exact far below what a pixel shows.
fn snap(value: f64) -> f64 {
    const GRID: f64 = 65536.0;
    // `+ 0.0`: a noise just under zero snaps to zero, not -0.
    (value * GRID).round() / GRID + 0.0
}

impl Moved {
    pub(super) fn new<S: Shape>(shape: &S, by: Vec2) -> Self {
        if let Some(rect) = shape.as_rect() {
            Moved::Rect(rect + by)
        } else if let Some(rounded) = shape.as_rounded_rect() {
            Moved::RoundedRect(rounded + by)
        } else if let Some(circle) = shape.as_circle() {
            Moved::Circle(circle + by)
        } else if let Some(line) = shape.as_line() {
            Moved::Line(Line::new(line.p0 + by, line.p1 + by))
        } else {
            let moved = |point: Point| Point::new(snap(point.x + by.x), snap(point.y + by.y));
            Moved::Path(
                shape
                    .path_elements(0.1)
                    .map(|element| match element {
                        PathEl::MoveTo(p) => PathEl::MoveTo(moved(p)),
                        PathEl::LineTo(p) => PathEl::LineTo(moved(p)),
                        PathEl::QuadTo(a, b) => PathEl::QuadTo(moved(a), moved(b)),
                        PathEl::CurveTo(a, b, c) => PathEl::CurveTo(moved(a), moved(b), moved(c)),
                        PathEl::ClosePath => PathEl::ClosePath,
                    })
                    .collect(),
            )
        }
    }
}

/// Runs `$body` with `$shape` bound to the shape a [`Moved`] holds.
macro_rules! each_moved {
    ($value:expr, $shape:ident => $body:expr) => {
        match &$value {
            Moved::Rect($shape) => $body,
            Moved::RoundedRect($shape) => $body,
            Moved::Circle($shape) => $body,
            Moved::Line($shape) => $body,
            Moved::Path($shape) => $body,
        }
    };
}
pub(super) use each_moved;

impl Retained {
    pub(super) fn new(previous: SceneCache, source: Scene, scale: f64) -> Self {
        Self {
            scale,
            transforms: Vec::with_capacity(previous.transforms.len()),
            runs: Vec::with_capacity(previous.runs.len()),
            spans: KeyMap::with_capacity_and_hasher(previous.spans.len(), Default::default()),
            previous,
            source,
            open: Vec::new(),
            frames: Vec::new(),
            #[cfg(test)]
            reused: (0, 0),
        }
    }

    /// Room in `encoding` for a frame like the last one.
    pub(super) fn reserve(&self, encoding: &mut Encoding) {
        let last = self.source.encoding();
        encoding.path_tags.reserve(last.path_tags.len());
        encoding.path_data.reserve(last.path_data.len());
        encoding.draw_tags.reserve(last.draw_tags.len());
        encoding.draw_data.reserve(last.draw_data.len());
        encoding.transforms.reserve(last.transforms.len());
        encoding.styles.reserve(last.styles.len());
    }

    /// Records the transforms and glyph runs encoded outside any moving subtree.
    pub(super) fn sync(&mut self, encoding: &Encoding) {
        let unplaced = |local| Placed {
            local,
            origin: None,
        };
        let transforms = &encoding.transforms[self.transforms.len()..];
        self.transforms
            .extend(transforms.iter().copied().map(unplaced));
        let runs = &encoding.resources.glyph_runs[self.runs.len()..];
        self.runs
            .extend(runs.iter().map(|run| unplaced(run.transform)));
    }

    /// The origin of the moving subtree whose coordinates paint is encoded in, if any.
    pub(super) fn frame(&self) -> Option<Point> {
        self.frames.last().copied()
    }

    /// `transform` for a paint at `origin`'s subtree: the local transform to encode and, for
    /// a shape in `transform`'s space, what moves it into the subtree's coordinates.
    pub(super) fn rebase(&self, transform: Affine, origin: Point, shaped: bool) -> (Affine, Vec2) {
        let scale = self.scale;
        // The painter's own coordinates (nearly every call): the shape moves by the origin.
        if shaped && transform == Affine::scale(scale) {
            return (transform, -origin.to_vec2());
        }
        let device = Affine::scale(scale) * origin;
        let to_local = Affine::translate(-device.to_vec2());
        // Worked out from where the box is, then snapped (see `snap`).
        let snapped = |local: Affine| {
            let [a, b, c, d, e, f] = local.as_coeffs();
            Affine::new([a, b, c, d, snap(e), snap(f)])
        };
        if !shaped {
            return (snapped(to_local * transform), Vec2::ZERO);
        }
        let at = transform.inverse() * device;
        let at = Vec2::new(snap(at.x), snap(at.y));
        (snapped(to_local * transform * Affine::translate(at)), -at)
    }

    /// Places what a paint at `origin`'s subtree encoded from `transforms` and `runs` on.
    pub(super) fn place(
        &mut self,
        encoding: &mut Encoding,
        (transforms, runs): (usize, usize),
        origin: Point,
    ) {
        let placement = placement(self.scale, origin);
        for transform in &mut encoding.transforms[transforms..] {
            self.transforms.push(Placed {
                local: *transform,
                origin: Some(origin),
            });
            *transform = placement * *transform;
        }
        for run in &mut encoding.resources.glyph_runs[runs..] {
            self.runs.push(Placed {
                local: run.transform,
                origin: Some(origin),
            });
            run.transform = placement * run.transform;
        }
    }

    /// `PaintTarget::cache_begin_at`: true when the last frame's range for `key` was added.
    pub(super) fn begin(
        &mut self,
        encoding: &mut Encoding,
        (key, reuse, origin, movable): (u64, bool, Point, bool),
        layers: usize,
    ) -> bool {
        self.sync(encoding);
        // Self-contained: what it encodes first carries its own transform and style.
        encoding.force_next_transform_and_style();
        let start = Offsets::of(encoding);
        if reuse
            && let Some(&span) = self.previous.spans.get(&key)
            && (span.origin == origin || (span.movable && movable))
        {
            self.copy(encoding, &span, origin - span.origin);
            // The state after it is what it left, but a glyph run's is unknown.
            encoding.force_next_transform_and_style();
            // Added instead of painted, what it holds still pins what holds it.
            if span.pinned {
                self.pin();
            }
            #[cfg(test)]
            if span.origin == origin {
                self.reused.0 += 1;
            } else {
                self.reused.1 += 1;
            }
            self.spans.insert(
                key,
                Span {
                    start,
                    end: Offsets::of(encoding),
                    origin,
                    movable: span.movable,
                    pinned: span.pinned,
                },
            );
            return true;
        }
        if movable {
            self.frames.push(origin);
        }
        self.open.push(Open {
            key,
            start,
            origin,
            movable,
            framed: movable,
            pinned: false,
            tainted: false,
            layers,
        });
        false
    }

    pub(super) fn end(&mut self, encoding: &mut Encoding, layers: usize) {
        self.sync(encoding);
        let Some(open) = self.open.pop() else {
            return;
        };
        if open.framed {
            self.frames.pop();
        }
        // Only a range whose layers close inside it, with nothing that cannot be reused.
        if !open.tainted && open.layers == layers {
            self.spans.insert(
                open.key,
                Span {
                    start: open.start,
                    end: Offsets::of(encoding),
                    origin: open.origin,
                    movable: open.movable,
                    pinned: open.pinned,
                },
            );
        }
        encoding.force_next_transform_and_style();
    }

    pub(super) fn taint(&mut self) {
        for open in &mut self.open {
            open.tainted = true;
        }
    }

    /// The open subtrees can no longer move; what they paint stays in their coordinates.
    pub(super) fn pin(&mut self) {
        for open in &mut self.open {
            open.movable = false;
            open.pinned = true;
        }
    }

    /// Adds the last frame's range `span` to `encoding`, moved by `by`.
    fn copy(&mut self, encoding: &mut Encoding, span: &Span, by: Vec2) {
        let previous = &self.previous;
        let (from, to) = (span.start, span.end);
        let source = self.source.encoding();
        let base = Offsets::of(encoding);
        let shift = |value: usize, from: usize, base: usize| value - from + base;
        let resources = &mut encoding.resources;
        let source_resources = &source.resources;
        resources
            .glyphs
            .extend_from_slice(&source_resources.glyphs[from.glyphs..to.glyphs]);
        resources
            .normalized_coords
            .extend_from_slice(&source_resources.normalized_coords[from.coords..to.coords]);
        resources
            .color_stops
            .extend_from_slice(&source_resources.color_stops[from.color_stops..to.color_stops]);
        resources.patches.extend(
            source_resources.patches[from.patches..to.patches]
                .iter()
                .map(|patch| match patch {
                    Patch::Ramp {
                        draw_data_offset,
                        stops,
                        extend,
                        interpolation_alpha_space,
                    } => Patch::Ramp {
                        draw_data_offset: shift(*draw_data_offset, from.draw_data, base.draw_data),
                        stops: shift(stops.start, from.color_stops, base.color_stops)
                            ..shift(stops.end, from.color_stops, base.color_stops),
                        extend: *extend,
                        interpolation_alpha_space: *interpolation_alpha_space,
                    },
                    Patch::GlyphRun { index } => Patch::GlyphRun {
                        index: shift(*index, from.glyph_runs, base.glyph_runs),
                    },
                    Patch::Image {
                        draw_data_offset,
                        image,
                    } => Patch::Image {
                        draw_data_offset: shift(*draw_data_offset, from.draw_data, base.draw_data),
                        image: image.clone(),
                    },
                }),
        );
        let scale = self.scale;
        // A transform placed in a subtree that moved, made again at the new origin.
        let moved = |transform: Transform, placed: Placed| match placed.origin {
            Some(origin) if by != Vec2::ZERO => {
                let origin = origin + by;
                (
                    placement(scale, origin) * placed.local,
                    Placed {
                        local: placed.local,
                        origin: Some(origin),
                    },
                )
            }
            _ => (transform, placed),
        };
        for (index, run) in source_resources.glyph_runs[from.glyph_runs..to.glyph_runs]
            .iter()
            .enumerate()
        {
            let mut run = run.clone();
            run.glyphs = shift(run.glyphs.start, from.glyphs, base.glyphs)
                ..shift(run.glyphs.end, from.glyphs, base.glyphs);
            run.normalized_coords = shift(run.normalized_coords.start, from.coords, base.coords)
                ..shift(run.normalized_coords.end, from.coords, base.coords);
            let offsets = &mut run.stream_offsets;
            offsets.path_tags = shift(offsets.path_tags, from.path_tags, base.path_tags);
            offsets.path_data = shift(offsets.path_data, from.path_data, base.path_data);
            offsets.draw_tags = shift(offsets.draw_tags, from.draw_tags, base.draw_tags);
            offsets.draw_data = shift(offsets.draw_data, from.draw_data, base.draw_data);
            offsets.transforms = shift(offsets.transforms, from.transforms, base.transforms);
            offsets.styles = shift(offsets.styles, from.styles, base.styles);
            let (transform, placed) = moved(run.transform, previous.runs[from.glyph_runs + index]);
            run.transform = transform;
            self.runs.push(placed);
            resources.glyph_runs.push(run);
        }
        encoding
            .path_tags
            .extend_from_slice(&source.path_tags[from.path_tags..to.path_tags]);
        encoding
            .path_data
            .extend_from_slice(&source.path_data[from.path_data..to.path_data]);
        encoding
            .draw_tags
            .extend_from_slice(&source.draw_tags[from.draw_tags..to.draw_tags]);
        encoding
            .draw_data
            .extend_from_slice(&source.draw_data[from.draw_data..to.draw_data]);
        encoding
            .styles
            .extend_from_slice(&source.styles[from.styles..to.styles]);
        for (index, transform) in source.transforms[from.transforms..to.transforms]
            .iter()
            .enumerate()
        {
            let (transform, placed) =
                moved(*transform, previous.transforms[from.transforms + index]);
            encoding.transforms.push(transform);
            self.transforms.push(placed);
        }
        encoding.n_paths += to.n_paths - from.n_paths;
        encoding.n_path_segments += to.n_path_segments - from.n_path_segments;
        encoding.n_clips += to.n_clips - from.n_clips;
    }

    /// The frame's record, for the next frame, with the scene it read from emptied for that
    /// frame to paint into (its pictures go with what it held).
    pub(super) fn finish(mut self, encoding: &Encoding) -> SceneCache {
        self.sync(encoding);
        let mut spare = self.source;
        spare.reset();
        SceneCache {
            painted: None,
            end: Offsets::of(encoding),
            spare,
            transforms: self.transforms,
            runs: self.runs,
            spans: self.spans,
            #[cfg(test)]
            reused: self.reused,
        }
    }
}
