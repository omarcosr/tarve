use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

mod inset_shadow;

use vello::kurbo::Point;
use vello::{
    Glyph, Scene,
    kurbo::{Affine, Rect, RoundedRect, Shape, Stroke, Vec2},
    peniko::{
        Blob, Color, ColorStop, Extend, Fill, FontData, Gradient, ImageAlphaType, ImageBrush,
        ImageData, ImageFormat, color::DynamicColor,
    },
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum GradientGeometry {
    /// Offsets 0 and 1 sit at `start` and `end`.
    Linear { start: Point, end: Point },
    /// Ellipse radii for a ray of 1; offsets 0 and 1 sit at the `start` and
    /// `end` multiples of those radii.
    Radial {
        center: Point,
        radius_x: f64,
        radius_y: f64,
        start: f64,
        end: f64,
    },
    /// CSS conic: `from` in radians (0 points up, clockwise). The angle's
    /// fraction of a turn past `from` maps offsets 0 and 1 to `start` and
    /// `end`.
    Conic {
        center: Point,
        from: f64,
        start: f64,
        end: f64,
    },
}

/// An image drawn 1:1 (one texel per device pixel, not rotated) moved to the
/// nearest whole device pixel. Layout rounds in logical pixels, so at 125 % or
/// 150 % such an image lands a fraction of a pixel off the grid and the sampler
/// blends neighbouring texels: a 30 px icon came out 31 px wide and soft.
/// Browsers snap 1:1 images the same way. Scaled images are left alone.
pub(crate) fn snap_unit_image(transform: Affine) -> Affine {
    let [a, b, c, d, e, f] = transform.as_coeffs();
    const EPS: f64 = 1e-3;
    if (a - 1.0).abs() < EPS && (d - 1.0).abs() < EPS && b.abs() < EPS && c.abs() < EPS {
        Affine::new([a, b, c, d, e.round(), f.round()])
    } else {
        transform
    }
}

#[cfg(test)]
mod snap_tests {
    use super::snap_unit_image;
    use vello::kurbo::Affine;

    #[test]
    fn unit_images_land_on_whole_pixels() {
        let t = snap_unit_image(Affine::new([1.0, 0.0, 0.0, 1.0, 1098.25, 15.5]));
        assert_eq!(t.as_coeffs(), [1.0, 0.0, 0.0, 1.0, 1098.0, 16.0]);
    }

    #[test]
    fn scaled_and_rotated_images_keep_their_place() {
        let scaled = Affine::new([1.25, 0.0, 0.0, 1.25, 10.3, 4.6]);
        assert_eq!(snap_unit_image(scaled), scaled);
        let rotated = Affine::rotate(0.3).then_translate((10.3, 4.6).into());
        assert_eq!(snap_unit_image(rotated), rotated);
    }
}

/// Everything when bounds cannot be computed (a non-finite transform).
pub(crate) const EVERYWHERE: Rect = Rect::new(-1e9, -1e9, 1e9, 1e9);

/// Device pixels a paint of `local` under `transform` can change.
pub(crate) fn device(transform: Affine, local: Rect) -> Rect {
    let rect = transform.transform_rect_bbox(local);
    if [rect.x0, rect.y0, rect.x1, rect.y1]
        .iter()
        .all(|value| value.is_finite())
    {
        // Antialiasing reaches one pixel past the geometry.
        rect.inflate(1.0, 1.0)
    } else {
        EVERYWHERE
    }
}

/// Device pixels `stroke` along a path within `local` can paint.
pub(crate) fn stroke_bounds(stroke: &Stroke, transform: Affine, local: Rect) -> Rect {
    // Miter joins reach up to miter_limit × half the width past the path.
    let reach = stroke.width * stroke.miter_limit.max(1.0) / 2.0 + 1.0;
    device(transform, local.inflate(reach, reach))
}

/// Device pixels a glyph run can paint, from the extent of its glyphs' origins (`x0`, `y0`,
/// `x1`, `y1`) at `size`: generous room for ascenders, descenders, the last glyph's advance and
/// italic or swash overhang.
pub(crate) fn run_bounds(transform: Affine, size: f32, [x0, y0, x1, y1]: [f64; 4]) -> Rect {
    let size = f64::from(size.abs());
    device(
        transform,
        Rect::new(x0 - size, y0 - size * 1.5, x1 + size * 2.0, y1 + size),
    )
}

/// The extent of the origins of `glyphs` (`run_bounds`).
pub(crate) fn glyph_extent(glyphs: &[PaintGlyph]) -> [f64; 4] {
    glyphs.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[x0, y0, x1, y1], glyph| {
            let (x, y) = (f64::from(glyph.x), f64::from(glyph.y));
            [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]
        },
    )
}

/// Fraction of a turn (0..1) of `point` around `center`, clockwise from
/// `from` (radians, 0 pointing up) in y-down coordinates, as CSS conics.
pub(crate) fn conic_turn(center: Point, from: f64, point: Point) -> f64 {
    let angle = (point.x - center.x).atan2(center.y - point.y);
    ((angle - from) / std::f64::consts::TAU).rem_euclid(1.0)
}

/// A CSS gradient resolved to local coordinates; stop offsets are sorted and
/// within 0..=1. `repeat` tiles the 0..1 pattern (repeating-*-gradient).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PaintGradient {
    pub geometry: GradientGeometry,
    pub stops: Vec<(f32, Color)>,
    pub repeat: bool,
}

impl PaintGradient {
    /// The same gradient moved by `by`.
    pub(crate) fn translated(&self, by: Vec2) -> PaintGradient {
        let geometry = match self.geometry {
            GradientGeometry::Linear { start, end } => GradientGeometry::Linear {
                start: start + by,
                end: end + by,
            },
            GradientGeometry::Radial {
                center,
                radius_x,
                radius_y,
                start,
                end,
            } => GradientGeometry::Radial {
                center: center + by,
                radius_x,
                radius_y,
                start,
                end,
            },
            GradientGeometry::Conic {
                center,
                from,
                start,
                end,
            } => GradientGeometry::Conic {
                center: center + by,
                from,
                start,
                end,
            },
        };
        PaintGradient {
            geometry,
            stops: self.stops.clone(),
            repeat: self.repeat,
        }
    }

    /// Colour at `point` (same coordinates as the geometry), interpolated
    /// in straight alpha like the D3D11 bands.
    pub(crate) fn sample(&self, point: Point) -> Color {
        let Some(first) = self.stops.first() else {
            return Color::TRANSPARENT;
        };
        let t = match self.geometry {
            GradientGeometry::Linear { start, end } => {
                let axis = end - start;
                (point - start).dot(axis) / axis.hypot2().max(1e-12)
            }
            GradientGeometry::Radial {
                center,
                radius_x,
                radius_y,
                start,
                end,
            } => {
                let distance = ((point.x - center.x) / radius_x.max(1e-6))
                    .hypot((point.y - center.y) / radius_y.max(1e-6));
                (distance - start) / (end - start).max(1e-9)
            }
            GradientGeometry::Conic {
                center,
                from,
                start,
                end,
            } => (conic_turn(center, from, point) - start) / (end - start).max(1e-9),
        };
        let t = if self.repeat {
            t - t.floor()
        } else {
            t.clamp(0.0, 1.0)
        } as f32;
        let index = self.stops.partition_point(|stop| stop.0 <= t);
        if index == 0 {
            return first.1;
        }
        let Some(&(end_offset, end_color)) = self.stops.get(index) else {
            return self.stops[self.stops.len() - 1].1;
        };
        let (start_offset, start_color) = self.stops[index - 1];
        let amount = if end_offset > start_offset {
            (t - start_offset) / (end_offset - start_offset)
        } else {
            1.0
        };
        let mut out = [0.0_f32; 4];
        for (channel, value) in out.iter_mut().enumerate() {
            *value = start_color.components[channel]
                + (end_color.components[channel] - start_color.components[channel]) * amount;
        }
        Color::new(out)
    }

    /// Peniko brush plus its brush transform: radial ellipses scale circles.
    pub(crate) fn brush(&self) -> (Gradient, Affine) {
        let stops: Vec<ColorStop> = self
            .stops
            .iter()
            .map(|(offset, color)| ColorStop {
                offset: *offset,
                color: DynamicColor::from_alpha_color(*color),
            })
            .collect();
        let (mut gradient, transform) = match self.geometry {
            GradientGeometry::Linear { start, end } => (
                Gradient::new_linear(start, end).with_stops(stops.as_slice()),
                Affine::IDENTITY,
            ),
            GradientGeometry::Radial {
                center,
                radius_x,
                radius_y,
                start,
                end,
            } => (
                if start <= 0.0 {
                    Gradient::new_radial(Point::ZERO, end as f32)
                } else {
                    Gradient::new_two_point_radial(
                        Point::ZERO,
                        start as f32,
                        Point::ZERO,
                        end as f32,
                    )
                }
                .with_stops(stops.as_slice()),
                Affine::translate(center.to_vec2())
                    * Affine::scale_non_uniform(radius_x.max(1e-6), radius_y.max(1e-6)),
            ),
            // Peniko sweeps measure from +x; rotating the brush puts angle 0
            // at `from`, so its 0..2π sweep is the CSS turn.
            GradientGeometry::Conic {
                center,
                from,
                start,
                end,
            } => (
                Gradient::new_sweep(
                    Point::ZERO,
                    (start * std::f64::consts::TAU) as f32,
                    (end * std::f64::consts::TAU).max(start * std::f64::consts::TAU + 1e-6) as f32,
                )
                .with_stops(stops.as_slice()),
                Affine::translate(center.to_vec2())
                    * Affine::rotate(from - std::f64::consts::FRAC_PI_2),
            ),
        };
        gradient.extend = if self.repeat {
            Extend::Repeat
        } else {
            Extend::Pad
        };
        (gradient, transform)
    }
}

use vello_cpu::{
    Image as CpuImage, ImageSource as CpuImageSource, Pixmap, RenderContext, Resources,
};

/// A CPU render context that rasterizes on the calling thread. Filter layers need one (the
/// threaded dispatcher of vello_cpu does not implement them), and a small offscreen pass gains
/// nothing from a pool of its own threads; only the window's frame rasterizes on several.
/// Fills the blurred rounded `rect` over `area`, the region its clip already bounds. An inset
/// shadow (`invert`) covers `area` minus the blur, so it fills `area` itself; an outer one only
/// reaches about 3σ past `rect`, which vello_cpu inflates the fill to.
pub(crate) fn fill_box_shadow(
    context: &mut RenderContext,
    area: &vello::kurbo::Rect,
    rect: &vello::kurbo::Rect,
    radius: f32,
    std_dev: f32,
    invert: bool,
) {
    if invert {
        context.fill_blurred_rounded_rect_in(&area.to_path(0.1), rect, radius, std_dev, true);
    } else {
        context.fill_blurred_rounded_rect(rect, radius, std_dev);
    }
}

pub(crate) fn single_threaded_context(width: u16, height: u16) -> RenderContext {
    let settings = vello_cpu::RenderSettings {
        num_threads: 0,
        ..Default::default()
    };
    RenderContext::new_with(width, height, settings)
}

#[derive(Clone, Copy)]
pub(crate) struct PaintGlyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

/// A run in a bold its family lacks: drawn a second time `offset` to the right (glyph space),
/// both passes blending once. `bounds`, under `bounds_transform`, holds both passes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FauxBold {
    pub offset: f64,
    pub bounds: Rect,
    pub bounds_transform: Affine,
}

/// `PaintTarget::draw_bold_glyphs` as two `draw_glyphs` passes, in a layer of the colour's
/// alpha when it is translucent (the overlap would blend twice).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_bold_passes<P: PaintTarget + ?Sized>(
    target: &mut P,
    font: &FontData,
    font_size: f32,
    normalized_coords: &[i16],
    transform: Affine,
    color: Color,
    glyphs: &[PaintGlyph],
    bold: &FauxBold,
) {
    let alpha = color.components[3];
    let layered = alpha < 1.0;
    let ink = if layered {
        color.with_alpha(1.0)
    } else {
        color
    };
    if layered {
        target.push_opacity(alpha, bold.bounds_transform, &bold.bounds);
    }
    target.draw_glyphs(font, font_size, normalized_coords, transform, ink, glyphs);
    target.draw_glyphs(
        font,
        font_size,
        normalized_coords,
        transform * Affine::translate((bold.offset, 0.0)),
        ink,
        glyphs,
    );
    if layered {
        target.pop_layer();
    }
}

/// Liquid glass: how the pixels already painted under a box show through it.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct GlassParams {
    /// Gaussian blur radius in CSS px (sigma = blur / 2).
    pub blur: f32,
    /// Colour saturation of the blurred backdrop; 1 leaves it.
    pub saturate: f32,
    /// How far in CSS px the backdrop bends along the rounded edge.
    pub refraction: f32,
    /// Brightness 0..1 of the rim, edge reflections and sheen.
    pub highlight: f32,
    /// How much the flat part enlarges the backdrop (0..0.3).
    pub magnify: f32,
    /// Boxes painted in one frame with the same non-zero key fuse like drops of
    /// liquid: one surface whose shapes join smoothly. 0 keeps the box alone.
    pub merge: u64,
    /// How far apart in CSS px two merged boxes start bridging.
    pub blend: f32,
    /// CSS `backdrop-filter` colour functions, run on the backdrop around its blur.
    pub backdrop: BackdropFilter,
}

/// CSS `backdrop-filter` colour functions in order, each with its amount
/// (`ColorFunction::matrix`): the first `pre` run before the blur, the rest after it.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct BackdropFilter {
    functions: Arc<[(ColorFunction, f32)]>,
    pre: usize,
}

/// `BackdropFilter` as the glass shaders run it: stages of rows R, G, B (the weights of R, G, B
/// and a constant, each result clamped), the `pre` stages before the blur first; and the share
/// of the filtered backdrop shown (`opacity()`).
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct BackdropStages {
    pub rows: Arc<[[f32; 4]]>,
    pub pre: usize,
    pub shown: f32,
}

impl Default for BackdropStages {
    fn default() -> Self {
        Self {
            rows: Arc::from([]),
            pre: 0,
            shown: 1.0,
        }
    }
}

impl BackdropStages {
    /// Whether the backdrop goes through nothing: the glass shaders' plain variant draws it.
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.shown >= 1.0
    }

    pub(crate) fn before_blur(&self) -> &[[f32; 4]] {
        &self.rows[..self.pre * 3]
    }

    pub(crate) fn after_blur(&self) -> &[[f32; 4]] {
        &self.rows[self.pre * 3..]
    }
}

impl BackdropFilter {
    pub(crate) fn new(
        functions: impl IntoIterator<Item = (ColorFunction, f32)>,
        pre: usize,
    ) -> Self {
        let functions: Arc<[(ColorFunction, f32)]> = functions.into_iter().collect();
        let pre = pre.min(functions.len());
        Self { functions, pre }
    }

    pub(crate) fn functions(&self) -> &[(ColorFunction, f32)] {
        &self.functions
    }

    /// How many of the functions run before the blur.
    pub(crate) fn pre(&self) -> usize {
        self.pre
    }

    /// The stages the shaders run. Functions share a stage while what the stage so far makes
    /// cannot leave 0..1, so one clamp at its end is the clamp after each of them; the
    /// functions before the blur and those after it never share one.
    pub(crate) fn stages(&self) -> BackdropStages {
        type Affine3 = [[f32; 4]; 3];
        fn compose(after: &Affine3, before: &Affine3) -> Affine3 {
            std::array::from_fn(|row| {
                let mut out = [0.0; 4];
                for (column, value) in out.iter_mut().enumerate() {
                    *value = (0..3)
                        .map(|k| after[row][k] * before[k][column])
                        .sum::<f32>()
                        + if column == 3 { after[row][3] } else { 0.0 };
                }
                out
            })
        }
        let leaves_range = |stage: &Affine3| {
            stage.iter().any(|row| {
                let high = row[3] + row[..3].iter().map(|w| w.max(0.0)).sum::<f32>();
                let low = row[3] + row[..3].iter().map(|w| w.min(0.0)).sum::<f32>();
                high > 1.0 + 1e-4 || low < -1e-4
            })
        };
        let mut shown = 1.0;
        let mut group = |functions: &[(ColorFunction, f32)]| {
            let mut stages: Vec<Affine3> = Vec::new();
            for &(function, amount) in functions {
                if function == ColorFunction::Opacity {
                    shown *= amount.min(1.0);
                    continue;
                }
                let matrix = function.matrix(amount);
                let step: Affine3 = std::array::from_fn(|row| {
                    [
                        matrix[row][0],
                        matrix[row][1],
                        matrix[row][2],
                        matrix[row][4],
                    ]
                });
                match stages.last_mut() {
                    Some(last) if !leaves_range(last) => *last = compose(&step, last),
                    _ => stages.push(step),
                }
            }
            stages
        };
        let before = group(&self.functions[..self.pre]);
        let after = group(&self.functions[self.pre..]);
        BackdropStages {
            rows: before.iter().chain(&after).flatten().copied().collect(),
            pre: before.len(),
            shown,
        }
    }
}

/// The padding-box corner radii: CSS shrinks each corner by the adjacent border
/// widths (`[top, right, bottom, left]`), never below zero, so a thick border on
/// one side flattens only the corners it touches.
pub(crate) fn inner_corner_radii(radii: [f64; 4], border: [f64; 4]) -> (f64, f64, f64, f64) {
    let [top, right, bottom, left] = border;
    (
        (radii[0] - top.max(left)).max(0.0),
        (radii[1] - top.max(right)).max(0.0),
        (radii[2] - bottom.max(right)).max(0.0),
        (radii[3] - bottom.max(left)).max(0.0),
    )
}

/// `PaintTarget::outer_box_shadow` through a clip: the shadow's area minus `shape`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn clipped_outer_box_shadow<P: PaintTarget + ?Sized>(
    target: &mut P,
    transform: Affine,
    area: Rect,
    rect: Rect,
    color: Color,
    radius: f64,
    std_dev: f64,
    shape: &RoundedRect,
) {
    let mut outside = area.to_path(0.1);
    outside.extend(shape.to_path(0.1));
    target.push_clip(Fill::EvenOdd, transform, &outside);
    target.box_shadow(transform, area, rect, color, radius, std_dev, false);
    target.pop_layer();
}

/// A table by retained painting key (`PaintTarget::cache_begin`). Keys are hashes already:
/// they index the table as they are.
pub(crate) type KeyMap<V> = HashMap<u64, V, std::hash::BuildHasherDefault<KeyHasher>>;

#[derive(Default)]
pub(crate) struct KeyHasher(u64);

impl std::hash::Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(*byte);
        }
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = value;
    }
}

/// A `spin` subtree handed to the system compositor (`PaintTarget::spin_layer`): painted once,
/// unturned, and turned by the compositor at the display's rate with no frames from the app.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) struct SpinLayer<'a> {
    /// The subtree's pixels, premultiplied RGBA, and what they hash to.
    pub image: &'a ImageData,
    pub key: u64,
    /// Where the image's top left corner goes and the point it turns about, in the device
    /// pixels the painter paints in.
    pub origin: Point,
    pub pivot: Point,
    /// Milliseconds per turn, and the angle (radians) it is at now.
    pub period_ms: f64,
    pub angle: f64,
}

pub(crate) trait PaintTarget {
    /// Whether `spin_layer` can take a spinning subtree (asked before painting one for it).
    fn composes_spin(&self) -> bool {
        false
    }
    /// Shows `layer` where the subtree is, turning, above what was painted so far: true when
    /// taken (the painter leaves the subtree out); false and it paints the subtree turned.
    fn spin_layer(&mut self, _id: &str, _layer: &SpinLayer<'_>) -> bool {
        false
    }
    /// The portal layer `id` is drawn past the window (`Tree::beyond_root`): what is painted
    /// until `end_beyond_root` goes to a window of its own, stacked as the calls come, which
    /// takes the pointer over `region` (device pixels in the root's coordinates). Targets
    /// without such windows paint it in place.
    fn begin_beyond_root(&mut self, _id: &str, _region: &[Rect]) {}
    fn end_beyond_root(&mut self) {}
    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S);
    /// Fills `shape` with a gradient. Targets without gradient support paint
    /// the first stop.
    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        if let Some((_, color)) = gradient.stops.first() {
            self.fill(Fill::NonZero, transform, *color, shape);
        }
    }
    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S);
    /// A border whose sides differ: the ring between `outer` and `outer` inset by
    /// `widths` (top, right, bottom, left), each inner corner shrunk by its
    /// adjacent widths as CSS does. Painted as one even-odd path by default.
    fn fill_ring(&mut self, transform: Affine, outer: &RoundedRect, widths: [f64; 4], color: Color)
    where
        Self: Sized,
    {
        fill_ring_path(self, transform, outer, widths, color);
    }
    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S);
    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, shape: &S);
    fn pop_layer(&mut self);
    /// CSS `mask-image` with a gradient: what is painted until `pop_mask` (same
    /// arguments) keeps `mask`'s alpha over `rect` and nothing outside it. Layered
    /// targets composite the mask over the group; targets without layers apply it per draw.
    fn push_mask(&mut self, transform: Affine, rect: Rect, _mask: &PaintGradient) {
        self.push_clip(Fill::NonZero, transform, &rect);
    }
    fn pop_mask(&mut self, _transform: Affine, _rect: Rect, _mask: &PaintGradient) {
        self.pop_layer();
    }
    /// Pre-multiplies `transform` onto everything painted until
    /// `pop_transform`. Only [`TransformTarget`] implements it.
    fn push_transform(&mut self, _transform: Affine) {}
    fn pop_transform(&mut self) {}
    /// CSS `filter` colour functions as a per-draw colour transform: every colour painted until
    /// `pop_color_filter` goes through the colour rows of `matrices`, in order. True when the
    /// target does it (only [`TransformTarget`]); images and videos keep their pixels.
    fn push_color_filter(&mut self, _matrices: &[ColorMatrix]) -> bool {
        false
    }
    fn pop_color_filter(&mut self) {}
    /// The node transforms pushed now, combined (what an image is drawn larger or smaller by).
    fn node_transform(&self) -> Affine {
        Affine::IDENTITY
    }
    /// Retained painting. Starts the paint of a subtree whose look `key` stands for. With
    /// `reuse`, true when the target holds what that paint recorded the last frame (it adds
    /// it again, and the painter skips the subtree). Otherwise false: the painter paints it,
    /// recorded under `key`, and closes it with `cache_end`. Targets that keep nothing
    /// answer false.
    fn cache_begin(&mut self, _key: u64, _reuse: bool) -> bool {
        false
    }
    /// `cache_begin` for a subtree whose box starts at `origin` (the painter's coordinates).
    /// `movable`: its paint does not depend on where it is (nothing of it is cut by the clip
    /// it is painted in), so a target that `moves_spans` may add what it recorded elsewhere,
    /// moved by where the box went. Otherwise it is reused only where it was recorded.
    fn cache_begin_at(&mut self, key: u64, reuse: bool, _origin: Point, _movable: bool) -> bool {
        self.cache_begin(key, reuse)
    }
    /// Whether the target moves what it recorded (`cache_begin_at`): the painter then lets a
    /// subtree that only moved reuse its paint.
    fn moves_spans(&self) -> bool {
        false
    }
    /// Ends the subtree `cache_begin` started (and answered false for).
    fn cache_end(&mut self) {}
    /// What was just painted cannot be reused in another frame (it reads more than the
    /// subtree's own state: an image, a video, a glass backdrop).
    fn cache_taint(&mut self) {}
    /// What was just painted is snapped to whole device pixels: it can be reused only where
    /// it was painted, not moved.
    fn cache_pin(&mut self) {}
    /// Retained scrolling. A scroll container's content starts: `clip` is the device rect it
    /// shows (in the coordinates the painter is in), `offset` its scroll in whole device
    /// pixels. True when the target places the content itself: the painter then paints it
    /// unscrolled (content coordinates) and the target moves everything by `-offset`, so a
    /// frame that only scrolls finds the content it painted before, only moved. Closed by
    /// `scroll_end`. Targets that move nothing answer false and get scrolled geometry.
    fn scroll_begin(&mut self, _key: u64, _clip: Rect, _offset: Vec2) -> bool {
        false
    }
    /// Ends the content `scroll_begin` started (and answered true for).
    fn scroll_end(&mut self) {}
    /// An inset shadow without blur: `area` minus the rounded `hole`, an even-odd ring.
    fn sharp_inset_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        hole: Rect,
        color: Color,
        radius: f64,
    ) {
        let mut ring = area.to_path(0.1);
        ring.extend(RoundedRect::from_rect(hole, radius).to_path(0.1));
        self.fill(Fill::EvenOdd, transform, color, &ring);
    }
    /// Gaussian-blurred rounded rectangle limited to `area`. With `invert`,
    /// paints `1 - coverage` over `area` (inset shadows); callers clip it.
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
    );
    /// An outer shadow: `box_shadow` outside `shape` (the box casting it), which it
    /// never shows through. Renderers that can cut the box out in the shader override it.
    #[allow(clippy::too_many_arguments)]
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
        clipped_outer_box_shadow(self, transform, area, rect, color, radius, std_dev, shape);
    }
    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine);
    /// A `<video>` picture with `transform` mapping its pixels into place.
    /// Renderers that sample the decoder's texture (D3D11) draw it directly;
    /// the others draw the copy in memory.
    fn draw_video(&mut self, id: &str, frame: &crate::video::VideoFrame, transform: Affine) {
        if let Some(pixels) = &frame.pixels {
            self.draw_image(
                &format!("video:{id}"),
                pixels,
                frame.pixel_transform(transform),
            );
        }
    }
    /// A `<canvas>`'s bitmap: `frame`, as `draw_video` draws it, whose pixels `pixmap` holds too
    /// (premultiplied). The CPU renderers draw `pixmap` as it is instead of converting `frame`'s.
    fn draw_bitmap(
        &mut self,
        id: &str,
        frame: &crate::video::VideoFrame,
        pixmap: &Arc<Pixmap>,
        transform: Affine,
    ) {
        let _ = pixmap;
        self.draw_video(id, frame, transform);
    }
    /// A `<surface>` of `size` (in the space `transform` maps): renderers that compose
    /// a producer's swap chain under the UI (D3D11) cut a hole for it; others paint nothing.
    fn draw_surface(&mut self, _id: &str, _transform: Affine, _size: (f64, f64)) {}
    /// `windowBackdrop`: the windows behind, blurred by the system compositor, under `rect`
    /// with `radius` corners. Renderers that compose under the UI (D3D11 on a see-through
    /// window) place it there; others paint nothing.
    fn window_backdrop(&mut self, _transform: Affine, _rect: Rect, _radius: f64) {}
    /// Liquid glass over `rect`: what was painted under it shows through blurred and
    /// bent at the rounded edge, under `tint`. Targets without a backdrop paint the tint.
    fn glass(
        &mut self,
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        _glass: &GlassParams,
    ) {
        if tint.components[3] > 0.0 {
            self.fill(
                Fill::NonZero,
                transform,
                tint,
                &RoundedRect::from_rect(rect, radius),
            );
        }
    }
    fn draw_glyphs(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
    );
    /// A faux bold run (`FauxBold`). Targets that rasterize glyphs themselves draw each
    /// glyph once, emboldened; others paint the two passes.
    #[allow(clippy::too_many_arguments)]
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

/// Wraps any target with a stack of node transforms (CSS `transform`), so
/// text, SVG, images and shadows in a transformed subtree follow it without
/// every paint helper threading an extra matrix.
pub(crate) struct TransformTarget<'a, P: PaintTarget> {
    inner: &'a mut P,
    stack: Vec<Affine>,
    /// Open scroll containers: whether the inner target took each one.
    scrolls: Vec<bool>,
    /// Open colour filters (`push_color_filter`): each the matrices colours go through there,
    /// the innermost filter's first.
    colors: Vec<Vec<ColorMatrix>>,
}

impl<'a, P: PaintTarget> TransformTarget<'a, P> {
    pub(crate) fn new(inner: &'a mut P) -> Self {
        Self {
            inner,
            stack: Vec::new(),
            scrolls: Vec::new(),
            colors: Vec::new(),
        }
    }

    fn recolor(&self, color: Color) -> Color {
        self.colors
            .last()
            .map_or(color, |matrices| recolor_rgb(matrices, color))
    }

    fn map(&self, transform: Affine) -> Affine {
        self.stack
            .last()
            .map_or(transform, |outer| *outer * transform)
    }

    /// `key` and the transform what is recorded under it is painted with, mixed well enough
    /// to index a `KeyMap` (splitmix64's finalizer per word).
    fn transformed_key(&self, key: u64) -> u64 {
        let mix = |value: u64| {
            let value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            value ^ (value >> 31)
        };
        let key = self
            .map(Affine::IDENTITY)
            .as_coeffs()
            .iter()
            .fold(mix(key), |hash, value| mix(hash ^ value.to_bits()));
        // What paints under a colour filter is recorded recoloured.
        self.colors
            .last()
            .into_iter()
            .flatten()
            .flatten()
            .flatten()
            .fold(key, |hash, value| mix(hash ^ u64::from(value.to_bits())))
    }
}

impl<P: PaintTarget> PaintTarget for TransformTarget<'_, P> {
    // Under a node transform the layer would not be where the subtree paints.
    fn composes_spin(&self) -> bool {
        self.stack.last().is_none_or(|top| *top == Affine::IDENTITY) && self.inner.composes_spin()
    }

    fn spin_layer(&mut self, id: &str, layer: &SpinLayer<'_>) -> bool {
        self.composes_spin() && self.inner.spin_layer(id, layer)
    }

    fn begin_beyond_root(&mut self, id: &str, region: &[Rect]) {
        self.inner.begin_beyond_root(id, region);
    }

    fn end_beyond_root(&mut self) {
        self.inner.end_beyond_root();
    }

    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S) {
        self.inner
            .fill(fill, self.map(transform), self.recolor(color), shape);
    }

    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        let Some(matrices) = self.colors.last() else {
            self.inner
                .fill_gradient(self.map(transform), gradient, shape);
            return;
        };
        let mut recolored = gradient.clone();
        for stop in &mut recolored.stops {
            stop.1 = recolor_rgb(matrices, stop.1);
        }
        self.inner
            .fill_gradient(self.map(transform), &recolored, shape);
    }

    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S) {
        self.inner
            .stroke(stroke, self.map(transform), self.recolor(color), shape);
    }

    fn fill_ring(
        &mut self,
        transform: Affine,
        outer: &RoundedRect,
        widths: [f64; 4],
        color: Color,
    ) {
        self.inner
            .fill_ring(self.map(transform), outer, widths, self.recolor(color));
    }

    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S) {
        self.inner.push_clip(fill, self.map(transform), shape);
    }

    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, shape: &S) {
        self.inner.push_opacity(alpha, self.map(transform), shape);
    }

    fn pop_layer(&mut self) {
        self.inner.pop_layer();
    }

    fn push_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.inner.push_mask(self.map(transform), rect, mask);
    }

    fn pop_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.inner.pop_mask(self.map(transform), rect, mask);
    }

    fn push_transform(&mut self, transform: Affine) {
        let next = self.map(transform);
        self.stack.push(next);
    }

    fn pop_transform(&mut self) {
        self.stack.pop();
    }

    fn push_color_filter(&mut self, matrices: &[ColorMatrix]) -> bool {
        let mut chain = matrices.to_vec();
        chain.extend(self.colors.last().into_iter().flatten());
        self.colors.push(chain);
        true
    }

    fn pop_color_filter(&mut self) {
        self.colors.pop();
    }

    fn node_transform(&self) -> Affine {
        self.map(Affine::IDENTITY)
    }

    fn cache_begin(&mut self, key: u64, reuse: bool) -> bool {
        let key = self.transformed_key(key);
        self.inner.cache_begin(key, reuse)
    }

    fn cache_begin_at(&mut self, key: u64, reuse: bool, origin: Point, movable: bool) -> bool {
        let key = self.transformed_key(key);
        // Under a transform a move in the painter's coordinates is not one on the device.
        let movable = movable && self.stack.last().is_none_or(|top| *top == Affine::IDENTITY);
        self.inner.cache_begin_at(key, reuse, origin, movable)
    }

    fn moves_spans(&self) -> bool {
        self.inner.moves_spans()
    }

    fn cache_end(&mut self) {
        self.inner.cache_end();
    }

    fn cache_taint(&mut self) {
        self.inner.cache_taint();
    }

    fn cache_pin(&mut self) {
        self.inner.cache_pin();
    }

    fn scroll_begin(&mut self, key: u64, clip: Rect, offset: Vec2) -> bool {
        // Under a transform the clip is not a device rect: the content paints scrolled.
        let taken = self.map(Affine::IDENTITY) == Affine::IDENTITY
            && self.inner.scroll_begin(key, clip, offset);
        self.scrolls.push(taken);
        taken
    }

    fn scroll_end(&mut self) {
        if self.scrolls.pop() == Some(true) {
            self.inner.scroll_end();
        }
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
        self.inner.box_shadow(
            self.map(transform),
            area,
            rect,
            self.recolor(color),
            radius,
            std_dev,
            invert,
        );
    }

    fn sharp_inset_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        hole: Rect,
        color: Color,
        radius: f64,
    ) {
        self.inner
            .sharp_inset_shadow(self.map(transform), area, hole, self.recolor(color), radius);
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
        self.inner.outer_box_shadow(
            self.map(transform),
            area,
            rect,
            self.recolor(color),
            radius,
            std_dev,
            shape,
        );
    }

    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine) {
        self.inner.draw_image(key, image, self.map(transform));
    }

    fn draw_video(&mut self, id: &str, frame: &crate::video::VideoFrame, transform: Affine) {
        self.inner.draw_video(id, frame, self.map(transform));
    }

    fn draw_bitmap(
        &mut self,
        id: &str,
        frame: &crate::video::VideoFrame,
        pixmap: &Arc<Pixmap>,
        transform: Affine,
    ) {
        self.inner
            .draw_bitmap(id, frame, pixmap, self.map(transform));
    }

    fn draw_surface(&mut self, id: &str, transform: Affine, size: (f64, f64)) {
        self.inner.draw_surface(id, self.map(transform), size);
    }

    fn window_backdrop(&mut self, transform: Affine, rect: Rect, radius: f64) {
        self.inner
            .window_backdrop(self.map(transform), rect, radius);
    }

    fn glass(
        &mut self,
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        glass: &GlassParams,
    ) {
        self.inner
            .glass(self.map(transform), rect, radius, self.recolor(tint), glass);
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
        self.inner.draw_glyphs(
            font,
            font_size,
            normalized_coords,
            self.map(transform),
            self.recolor(color),
            glyphs,
        );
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
        let bold = FauxBold {
            bounds_transform: self.map(bold.bounds_transform),
            ..*bold
        };
        self.inner.draw_bold_glyphs(
            font,
            font_size,
            normalized_coords,
            self.map(transform),
            self.recolor(color),
            glyphs,
            &bold,
        );
    }
}

impl PaintTarget for Scene {
    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S) {
        self.fill(fill, transform, color, None, shape);
    }

    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        let (brush, brush_transform) = gradient.brush();
        self.fill(
            Fill::NonZero,
            transform,
            &brush,
            Some(brush_transform),
            shape,
        );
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
        if !invert {
            self.draw_blurred_rounded_rect_in(
                &area, transform, rect, color, radius, std_dev, false,
            );
            return;
        }
        inset_shadow::draw(self, transform, area, rect, color, radius, std_dev);
    }

    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S) {
        self.stroke(stroke, transform, color, None, shape);
    }

    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S) {
        self.push_clip_layer(fill, transform, shape);
    }

    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, shape: &S) {
        self.push_layer(
            Fill::NonZero,
            vello::peniko::BlendMode::default(),
            alpha.clamp(0.0, 1.0),
            transform,
            shape,
        );
    }

    fn pop_layer(&mut self) {
        self.pop_layer();
    }

    fn push_mask(&mut self, transform: Affine, rect: Rect, _mask: &PaintGradient) {
        self.push_layer(
            Fill::NonZero,
            vello::peniko::BlendMode::default(),
            1.0,
            transform,
            &rect,
        );
    }

    fn pop_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        // DestIn: the group keeps what the mask covers, by its alpha.
        self.push_layer(
            Fill::NonZero,
            vello::peniko::BlendMode::new(
                vello::peniko::Mix::Normal,
                vello::peniko::Compose::DestIn,
            ),
            1.0,
            transform,
            &rect,
        );
        PaintTarget::fill_gradient(self, transform, mask, &rect);
        self.pop_layer();
        self.pop_layer();
    }

    fn draw_image(&mut self, _key: &str, image: &ImageData, transform: Affine) {
        self.draw_image(&ImageBrush::new(image.clone()), transform);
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
        self.draw_glyphs(font)
            .font_size(font_size)
            .normalized_coords(normalized_coords)
            .transform(transform)
            .brush(color)
            .draw(
                Fill::NonZero,
                glyphs.iter().map(|glyph| Glyph {
                    id: glyph.id,
                    x: glyph.x,
                    y: glyph.y,
                }),
            );
    }
}

pub(crate) struct CpuCachedImage {
    data: Blob<u8>,
    width: u32,
    height: u32,
    format: ImageFormat,
    alpha_type: ImageAlphaType,
    pixmap: Arc<Pixmap>,
}

impl CpuCachedImage {
    fn matches(&self, image: &ImageData) -> bool {
        self.data.id() == image.data.id()
            && self.width == image.width
            && self.height == image.height
            && self.format == image.format
            && self.alpha_type == image.alpha_type
    }
}

/// Paints straight into the rasterizer (the browser build; native records a [`crate::cpu_display::DisplayList`]).
#[cfg_attr(not(any(test, target_arch = "wasm32")), allow(dead_code))]
pub(crate) struct CpuPaintTarget<'a> {
    context: &'a mut RenderContext,
    resources: &'a mut Resources,
    images: &'a mut HashMap<String, CpuCachedImage>,
    used_images: HashSet<String>,
}

#[cfg_attr(not(any(test, target_arch = "wasm32")), allow(dead_code))]
impl<'a> CpuPaintTarget<'a> {
    pub(crate) fn new(
        context: &'a mut RenderContext,
        resources: &'a mut Resources,
        images: &'a mut HashMap<String, CpuCachedImage>,
    ) -> Self {
        Self {
            context,
            resources,
            images,
            used_images: HashSet::new(),
        }
    }

    /// `pixmap`'s pixels, `transform` mapping them into place.
    fn draw_pixmap(&mut self, pixmap: Arc<Pixmap>, transform: Affine) {
        let rect = vello_cpu::kurbo::Rect::new(
            0.0,
            0.0,
            f64::from(pixmap.width()),
            f64::from(pixmap.height()),
        );
        self.context.set_transform(transform);
        self.context.set_paint(CpuImage {
            image: CpuImageSource::Pixmap(pixmap),
            sampler: vello_cpu::peniko::ImageSampler::default(),
        });
        self.context.fill_rect(&rect);
    }

    pub(crate) fn image_pixmap(image: &ImageData) -> Option<Pixmap> {
        let width = u16::try_from(image.width).ok()?;
        let height = u16::try_from(image.height).ok()?;
        let source = image.data.data();
        if source.len() != usize::from(width) * usize::from(height) * 4 {
            return None;
        }
        let mut pixels = Vec::with_capacity(source.len());
        let mut opaque = true;
        for pixel in source.as_chunks::<4>().0 {
            let (r, g, b, a) = match image.format {
                ImageFormat::Rgba8 => (pixel[0], pixel[1], pixel[2], pixel[3]),
                ImageFormat::Bgra8 => (pixel[2], pixel[1], pixel[0], pixel[3]),
                _ => return None,
            };
            let premultiply =
                |channel: u8| -> u8 { ((u16::from(channel) * u16::from(a) + 127) / 255) as u8 };
            let (r, g, b) = match image.alpha_type {
                vello::peniko::ImageAlphaType::Alpha => {
                    (premultiply(r), premultiply(g), premultiply(b))
                }
                vello::peniko::ImageAlphaType::AlphaPremultiplied => (r, g, b),
            };
            opaque &= a == u8::MAX;
            pixels.extend_from_slice(&[r, g, b, a]);
        }
        let metadata = vello_common::pixmap::PixelMetadata::new(
            vello::peniko::ImageAlphaType::AlphaPremultiplied,
            !opaque,
        );
        Some(Pixmap::from_parts(pixels, width, height, metadata))
    }

    pub(crate) fn finish(self) {
        self.images.retain(|key, _| self.used_images.contains(key));
    }
}

/// The CPU pixmap for an image, converted once per key and data and kept while used.
pub(crate) fn cached_cpu_pixmap(
    images: &mut HashMap<String, CpuCachedImage>,
    used: &mut HashSet<String>,
    key: &str,
    image: &ImageData,
) -> Option<Arc<Pixmap>> {
    cached_cpu_derived(images, used, key, image, || {
        CpuPaintTarget::image_pixmap(image)
    })
}

/// A pixmap `make` builds from an image, kept under `key` while used and built again when the
/// image's data changes.
pub(crate) fn cached_cpu_derived(
    images: &mut HashMap<String, CpuCachedImage>,
    used: &mut HashSet<String>,
    key: &str,
    image: &ImageData,
    make: impl FnOnce() -> Option<Pixmap>,
) -> Option<Arc<Pixmap>> {
    let stale = images.get(key).is_none_or(|cached| !cached.matches(image));
    if stale {
        let Some(pixmap) = make() else {
            images.remove(key);
            return None;
        };
        images.insert(
            key.to_string(),
            CpuCachedImage {
                data: image.data.clone(),
                width: image.width,
                height: image.height,
                format: image.format,
                alpha_type: image.alpha_type,
                pixmap: Arc::new(pixmap),
            },
        );
    }
    used.insert(key.to_string());
    images.get(key).map(|cached| cached.pixmap.clone())
}

impl PaintTarget for CpuPaintTarget<'_> {
    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S) {
        self.context.set_fill_rule(fill);
        self.context.set_transform(transform);
        self.context.set_paint(color);
        self.context.fill_path(&shape.to_path(0.1));
    }

    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        let (brush, brush_transform) = gradient.brush();
        self.context.set_fill_rule(Fill::NonZero);
        self.context.set_transform(transform);
        self.context.set_paint(brush);
        self.context.set_paint_transform(brush_transform);
        self.context.fill_path(&shape.to_path(0.1));
        self.context.set_paint_transform(Affine::IDENTITY);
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
        self.context.set_fill_rule(Fill::NonZero);
        self.context.set_transform(transform);
        self.context.push_clip_layer(&area.to_path(0.1));
        self.context.set_paint(color);
        fill_box_shadow(
            self.context,
            &area,
            &rect,
            radius as f32,
            std_dev as f32,
            invert,
        );
        self.context.pop_layer();
    }

    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S) {
        self.context.set_stroke(stroke.clone());
        self.context.set_transform(transform);
        self.context.set_paint(color);
        self.context.stroke_path(&shape.to_path(0.1));
    }

    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S) {
        self.context.set_fill_rule(fill);
        self.context.set_transform(transform);
        self.context.push_clip_layer(&shape.to_path(0.1));
    }

    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, shape: &S) {
        self.context.set_fill_rule(Fill::NonZero);
        self.context.set_transform(transform);
        self.context.push_layer(
            Some(&shape.to_path(0.1)),
            None,
            Some(alpha.clamp(0.0, 1.0)),
            None,
            None,
        );
    }

    fn pop_layer(&mut self) {
        self.context.pop_layer();
    }

    fn push_mask(&mut self, transform: Affine, rect: Rect, _mask: &PaintGradient) {
        self.push_opacity(1.0, transform, &rect);
    }

    fn pop_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.context.set_fill_rule(Fill::NonZero);
        self.context.set_transform(transform);
        self.context.push_layer(
            Some(&rect.to_path(0.1)),
            Some(vello_cpu::peniko::BlendMode::new(
                vello_cpu::peniko::Mix::Normal,
                vello_cpu::peniko::Compose::DestIn,
            )),
            None,
            None,
            None,
        );
        self.fill_gradient(transform, mask, &rect);
        self.context.pop_layer();
        self.context.pop_layer();
    }

    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine) {
        let Some(pixmap) = cached_cpu_pixmap(self.images, &mut self.used_images, key, image) else {
            return;
        };
        self.draw_pixmap(pixmap, transform);
    }

    fn draw_bitmap(
        &mut self,
        _id: &str,
        frame: &crate::video::VideoFrame,
        pixmap: &Arc<Pixmap>,
        transform: Affine,
    ) {
        self.draw_pixmap(pixmap.clone(), frame.pixel_transform(transform));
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
        self.context.set_transform(transform);
        self.context.set_paint(color);
        // A glyph that fails to render is skipped; the rest of the run still draws.
        let _ = self
            .context
            .glyph_run(self.resources, font)
            .font_size(font_size)
            .normalized_coords(normalized_coords)
            .fill_glyphs(glyphs.iter().map(|glyph| vello_cpu::Glyph {
                id: glyph.id,
                x: glyph.x,
                y: glyph.y,
            }));
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod display_list;
mod filter;
#[cfg(test)]
mod tests;
#[allow(unused_imports)]
pub(crate) use filter::*;

/// A border ring (the area between `outer` and the box inset by `widths`) filled as a path.
/// A side without width (`border-right` and `border-bottom` only) must not leave the inner
/// edge on top of the outer one: both would antialias and show a faint line where CSS paints
/// nothing. There the inner box runs past the outer one and the outer shape clips the fill.
pub(crate) fn fill_ring_path<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    outer: &RoundedRect,
    widths: [f64; 4],
    color: Color,
) {
    let rect = outer.rect();
    let [top, right, bottom, left] = widths;
    let open = widths.iter().any(|width| *width <= 0.0);
    let past = |width: f64| if width <= 0.0 { 2.0 } else { 0.0 };
    let inner = Rect::new(
        rect.x0 + left - past(left),
        rect.y0 + top - past(top),
        (rect.x1 - right).max(rect.x0 + left) + past(right),
        (rect.y1 - bottom).max(rect.y0 + top) + past(bottom),
    );
    let radii = outer.radii();
    let outer_radii = [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    ];
    let (a, b, c, d) = inner_corner_radii(outer_radii, widths);
    let mut inner_radii = [a, b, c, d];
    if open {
        // A corner between two open sides lies outside the outer box: square it.
        for (corner, (a, b)) in [(top, left), (top, right), (bottom, right), (bottom, left)]
            .into_iter()
            .enumerate()
        {
            if a <= 0.0 && b <= 0.0 {
                inner_radii[corner] = 0.0;
            }
        }
    }
    let mut ring = if open {
        RoundedRect::from_rect(rect.inflate(3.0, 3.0), 0.0).to_path(0.1)
    } else {
        outer.to_path(0.1)
    };
    let [a, b, c, d] = inner_radii;
    ring.extend(RoundedRect::from_rect(inner, (a, b, c, d)).path_elements(0.1));
    if open {
        target.push_clip(Fill::NonZero, transform, outer);
        target.fill(Fill::EvenOdd, transform, color, &ring);
        target.pop_layer();
    } else {
        target.fill(Fill::EvenOdd, transform, color, &ring);
    }
}
