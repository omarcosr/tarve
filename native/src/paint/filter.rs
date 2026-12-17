use super::*;

/// A colour matrix on straight-alpha channels, each result clamped to 0..1: rows R, G, B, A,
/// columns R, G, B, A and a constant.
pub(crate) type ColorMatrix = [[f32; 5]; 4];

const IDENTITY: ColorMatrix = [
    [1.0, 0.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 0.0, 1.0, 0.0],
];

/// A CSS filter function of an amount, as Filter Effects defines it. Like Chrome, its matrix
/// works on the sRGB-encoded channels (a filter function ignores `color-interpolation-filters`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorFunction {
    Brightness,
    Contrast,
    Grayscale,
    HueRotate,
    Invert,
    Opacity,
    Saturate,
    Sepia,
}

impl ColorFunction {
    pub(crate) const ALL: [ColorFunction; 8] = [
        Self::Brightness,
        Self::Contrast,
        Self::Grayscale,
        Self::HueRotate,
        Self::Invert,
        Self::Opacity,
        Self::Saturate,
        Self::Sepia,
    ];

    /// The function by its style key (`hueRotate` for `hue-rotate()`).
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "brightness" => Self::Brightness,
            "contrast" => Self::Contrast,
            "grayscale" => Self::Grayscale,
            "hueRotate" => Self::HueRotate,
            "invert" => Self::Invert,
            "opacity" => Self::Opacity,
            "saturate" => Self::Saturate,
            "sepia" => Self::Sepia,
            _ => return None,
        })
    }

    /// The amount that changes nothing.
    pub(crate) fn identity(self) -> f32 {
        match self {
            Self::Grayscale | Self::HueRotate | Self::Invert | Self::Sepia => 0.0,
            _ => 1.0,
        }
    }

    /// The matrix for `amount`: a fraction (1 is 100%), degrees for `HueRotate`. Grayscale,
    /// invert, opacity and sepia stop at 100%.
    pub(crate) fn matrix(self, amount: f32) -> ColorMatrix {
        let mut matrix = IDENTITY;
        let mut colours = |rows: [[f32; 3]; 3], constant: f32| {
            for (row, values) in matrix.iter_mut().zip(rows) {
                row[..3].copy_from_slice(&values);
                row[4] = constant;
            }
        };
        let scale = |value: f32| [[value, 0.0, 0.0], [0.0, value, 0.0], [0.0, 0.0, value]];
        let full = amount.min(1.0);
        let s = 1.0 - full;
        match self {
            Self::Brightness => colours(scale(amount), 0.0),
            Self::Contrast => colours(scale(amount), 0.5 - 0.5 * amount),
            Self::Invert => colours(scale(1.0 - 2.0 * full), full),
            Self::Grayscale => colours(
                [
                    [
                        0.2126 + 0.7874 * s,
                        0.7152 - 0.7152 * s,
                        0.0722 - 0.0722 * s,
                    ],
                    [
                        0.2126 - 0.2126 * s,
                        0.7152 + 0.2848 * s,
                        0.0722 - 0.0722 * s,
                    ],
                    [
                        0.2126 - 0.2126 * s,
                        0.7152 - 0.7152 * s,
                        0.0722 + 0.9278 * s,
                    ],
                ],
                0.0,
            ),
            Self::Sepia => colours(
                [
                    [0.393 + 0.607 * s, 0.769 - 0.769 * s, 0.189 - 0.189 * s],
                    [0.349 - 0.349 * s, 0.686 + 0.314 * s, 0.168 - 0.168 * s],
                    [0.272 - 0.272 * s, 0.534 - 0.534 * s, 0.131 + 0.869 * s],
                ],
                0.0,
            ),
            Self::Saturate => {
                let s = amount;
                colours(
                    [
                        [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
                        [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
                        [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
                    ],
                    0.0,
                );
            }
            Self::HueRotate => {
                let (sin, cos) = amount.to_radians().sin_cos();
                colours(
                    [
                        [
                            0.213 + cos * 0.787 - sin * 0.213,
                            0.715 - cos * 0.715 - sin * 0.715,
                            0.072 - cos * 0.072 + sin * 0.928,
                        ],
                        [
                            0.213 - cos * 0.213 + sin * 0.143,
                            0.715 + cos * 0.285 + sin * 0.140,
                            0.072 - cos * 0.072 - sin * 0.283,
                        ],
                        [
                            0.213 - cos * 0.213 - sin * 0.787,
                            0.715 - cos * 0.715 + sin * 0.715,
                            0.072 + cos * 0.928 + sin * 0.072,
                        ],
                    ],
                    0.0,
                );
            }
            Self::Opacity => matrix[3][3] = full,
        }
        matrix
    }
}

/// `matrix` applied to straight RGBA, each channel clamped.
pub(crate) fn recolor(matrix: &ColorMatrix, [r, g, b, a]: [f32; 4]) -> [f32; 4] {
    let input = [r, g, b, a, 1.0];
    matrix.map(|row| {
        row.iter()
            .zip(input)
            .map(|(weight, channel)| weight * channel)
            .sum::<f32>()
            .clamp(0.0, 1.0)
    })
}

/// `color` through the colour rows of `matrices`, in order; its alpha stays (an `opacity()` in
/// them is an opacity group of its own, `Tree::paint_node_content`).
pub(crate) fn recolor_rgb(matrices: &[ColorMatrix], color: Color) -> Color {
    let alpha = color.components[3];
    let mut out = color.components;
    for matrix in matrices {
        out = recolor(matrix, out);
        out[3] = alpha;
    }
    Color::new(out)
}

/// A step of CSS `filter`, in device pixels.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FilterStep {
    /// `blur()`: the Gaussian's standard deviation.
    Blur(f64),
    Matrix(ColorMatrix),
    /// The image's alpha, offset and blurred, in a colour under the image.
    DropShadow {
        offset: vello::kurbo::Vec2,
        sigma: f64,
        color: Color,
    },
}

/// CSS `filter` a CPU layer applies: its steps in order, in device pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FilterSpec {
    pub steps: Vec<FilterStep>,
}

impl FilterSpec {
    /// How far past what is painted the filter can draw (device pixels).
    pub(crate) fn reach(&self) -> f64 {
        self.steps
            .iter()
            .map(|step| match step {
                FilterStep::Blur(sigma) => sigma * 3.0,
                FilterStep::Matrix(_) => 0.0,
                FilterStep::DropShadow { offset, sigma, .. } => {
                    offset.x.abs().max(offset.y.abs()) + sigma * 3.0
                }
            })
            .sum::<f64>()
            + 1.0
    }
}

/// Hashes every paint call instead of drawing: two equal hashes paint the same pixels.
/// A filtered subtree is rasterized again only when its hash changes.
pub(crate) struct PaintHasher(std::collections::hash_map::DefaultHasher);

impl PaintHasher {
    pub(crate) fn new() -> Self {
        Self(std::collections::hash_map::DefaultHasher::new())
    }
    pub(crate) fn finish(&self) -> u64 {
        std::hash::Hasher::finish(&self.0)
    }
    pub(super) fn word(&mut self, tag: u8, values: &[f64]) {
        use std::hash::Hash;
        tag.hash(&mut self.0);
        for value in values {
            value.to_bits().hash(&mut self.0);
        }
    }
    pub(super) fn affine(&mut self, transform: Affine) {
        self.word(0, &transform.as_coeffs());
    }
    pub(super) fn color(&mut self, color: Color) {
        let [r, g, b, a] = color.components;
        self.word(1, &[r.into(), g.into(), b.into(), a.into()]);
    }
    pub(super) fn shape<S: Shape>(&mut self, shape: &S) {
        use vello::kurbo::PathEl;
        for element in shape.path_elements(0.1) {
            match element {
                PathEl::MoveTo(p) => self.word(2, &[p.x, p.y]),
                PathEl::LineTo(p) => self.word(3, &[p.x, p.y]),
                PathEl::QuadTo(a, b) => self.word(4, &[a.x, a.y, b.x, b.y]),
                PathEl::CurveTo(a, b, c) => self.word(5, &[a.x, a.y, b.x, b.y, c.x, c.y]),
                PathEl::ClosePath => self.word(6, &[]),
            }
        }
    }
    pub(super) fn text(&mut self, text: &str) {
        use std::hash::Hash;
        text.hash(&mut self.0);
    }
}

impl PaintTarget for PaintHasher {
    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S) {
        self.word(10, &[f64::from(fill as u8)]);
        self.affine(transform);
        self.color(color);
        self.shape(shape);
    }
    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        self.word(11, &[]);
        self.affine(transform);
        self.text(&format!("{gradient:?}"));
        self.shape(shape);
    }
    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S) {
        self.word(12, &[stroke.width]);
        self.text(&format!("{stroke:?}"));
        self.affine(transform);
        self.color(color);
        self.shape(shape);
    }
    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S) {
        self.word(13, &[f64::from(fill as u8)]);
        self.affine(transform);
        self.shape(shape);
    }
    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, shape: &S) {
        self.word(14, &[f64::from(alpha)]);
        self.affine(transform);
        self.shape(shape);
    }
    fn pop_layer(&mut self) {
        self.word(15, &[]);
    }
    fn push_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.word(16, &[rect.x0, rect.y0, rect.x1, rect.y1]);
        self.affine(transform);
        self.text(&format!("{mask:?}"));
    }
    fn pop_mask(&mut self, _transform: Affine, _rect: Rect, _mask: &PaintGradient) {
        self.word(17, &[]);
    }
    fn push_transform(&mut self, transform: Affine) {
        self.word(18, &[]);
        self.affine(transform);
    }
    fn pop_transform(&mut self) {
        self.word(19, &[]);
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
        self.word(
            20,
            &[
                area.x0,
                area.y0,
                area.x1,
                area.y1,
                rect.x0,
                rect.y0,
                rect.x1,
                rect.y1,
                radius,
                std_dev,
                f64::from(u8::from(invert)),
            ],
        );
        self.affine(transform);
        self.color(color);
    }
    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine) {
        self.word(
            21,
            &[
                f64::from(image.width),
                f64::from(image.height),
                image.data.id() as f64,
            ],
        );
        self.text(key);
        self.affine(transform);
    }
    fn glass(
        &mut self,
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        glass: &GlassParams,
    ) {
        self.word(22, &[rect.x0, rect.y0, rect.x1, rect.y1, radius]);
        self.text(&format!("{glass:?}"));
        self.affine(transform);
        self.color(tint);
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
        self.word(
            23,
            &[
                font.data.id() as f64,
                f64::from(font.index),
                f64::from(font_size),
            ],
        );
        for coord in normalized_coords {
            self.word(24, &[f64::from(*coord)]);
        }
        self.affine(transform);
        self.color(color);
        for glyph in glyphs {
            self.word(
                25,
                &[f64::from(glyph.id), f64::from(glyph.x), f64::from(glyph.y)],
            );
        }
    }
}

/// What a box paints, for whether a `filter` can run per draw (`Tree::draws_like_a_layer`):
/// the colour of each draw of a solid colour, and whether it paints anything else (a gradient,
/// glyphs, an image, a video, a bitmap, a surface, glass, a window backdrop).
#[derive(Default)]
pub(crate) struct ColorDrawProbe {
    pub colors: Vec<Color>,
    pub other: bool,
    /// The first draw is a fill of a box with one corner radius.
    pub plain_box: bool,
}

impl ColorDrawProbe {
    fn draw(&mut self, color: Color, plain_box: bool) {
        if color.components[3] > 0.0 {
            if self.colors.is_empty() {
                self.plain_box = plain_box;
            }
            self.colors.push(color);
        }
    }
}

impl PaintTarget for ColorDrawProbe {
    fn fill<S: Shape>(&mut self, fill: Fill, _: Affine, color: Color, shape: &S) {
        let plain = fill == Fill::NonZero
            && (shape.as_rect().is_some()
                || shape
                    .as_rounded_rect()
                    .is_some_and(|rect| rect.radii().as_single_radius().is_some()));
        self.draw(color, plain);
    }
    fn fill_gradient<S: Shape>(&mut self, _: Affine, _: &PaintGradient, _: &S) {
        self.other = true;
    }
    fn stroke<S: Shape>(&mut self, _: &Stroke, _: Affine, color: Color, _: &S) {
        self.draw(color, false);
    }
    fn push_clip<S: Shape>(&mut self, _: Fill, _: Affine, _: &S) {}
    fn push_opacity<S: Shape>(&mut self, _: f32, _: Affine, _: &S) {}
    fn pop_layer(&mut self) {}
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, color: Color, _: f64, _: f64, _: bool) {
        self.draw(color, false);
    }
    fn draw_image(&mut self, _: &str, _: &ImageData, _: Affine) {
        self.other = true;
    }
    fn draw_video(&mut self, _: &str, _: &crate::video::VideoFrame, _: Affine) {
        self.other = true;
    }
    fn draw_bitmap(&mut self, _: &str, _: &crate::video::VideoFrame, _: &Arc<Pixmap>, _: Affine) {
        self.other = true;
    }
    fn draw_surface(&mut self, _: &str, _: Affine, _: (f64, f64)) {
        self.other = true;
    }
    fn window_backdrop(&mut self, _: Affine, _: Rect, _: f64) {
        self.other = true;
    }
    fn glass(&mut self, _: Affine, _: Rect, _: f64, _: Color, _: &GlassParams) {
        self.other = true;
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
        self.other = true;
    }
}

/// What `paint` draws into a `width`×`height` CPU target, through `filter`: RGBA8 pixels,
/// premultiplied. GPU renderers draw a filtered subtree from these as an image. Blurs and drop
/// shadows alone are vello_cpu filter layers; with a colour function among them every step
/// runs on the painted pixels in order (`canvas::filtered`, which canvas `filter` uses too).
pub(crate) fn rasterize_filtered(
    width: u16,
    height: u16,
    filter: &FilterSpec,
    paint: impl FnOnce(&mut CpuPaintTarget<'_>),
) -> Vec<u8> {
    use vello_common::filter_effects::{EdgeMode, Filter, FilterPrimitive};
    let mut context = crate::paint::single_threaded_context(width, height);
    let mut resources = Resources::new();
    let mut images = HashMap::new();
    let recolors = filter
        .steps
        .iter()
        .any(|step| matches!(step, FilterStep::Matrix(_)));
    let mut layers = 0;
    // The first step is the innermost layer: its filter runs first.
    for step in filter.steps.iter().rev().filter(|_| !recolors) {
        let primitive = match *step {
            FilterStep::Blur(sigma) if sigma > 0.0 => FilterPrimitive::GaussianBlur {
                std_deviation_x: sigma as f32,
                std_deviation_y: sigma as f32,
                edge_mode: EdgeMode::None,
            },
            FilterStep::DropShadow {
                offset,
                sigma,
                color,
            } => FilterPrimitive::DropShadow {
                dx: offset.x as f32,
                dy: offset.y as f32,
                std_deviation: sigma as f32,
                color,
                edge_mode: EdgeMode::None,
            },
            _ => continue,
        };
        context.push_layer(
            None,
            None,
            None,
            None,
            Some(Filter::from_primitive(primitive)),
        );
        layers += 1;
    }
    {
        let mut target = CpuPaintTarget::new(&mut context, &mut resources, &mut images);
        paint(&mut target);
    }
    for _ in 0..layers {
        context.pop_layer();
    }
    context.flush();
    let mut pixmap = Pixmap::new(width, height);
    context.render(&mut pixmap, &mut resources);
    if recolors && let Some(filtered) = crate::canvas::filtered(&pixmap, &filter.steps) {
        return filtered.data_as_u8_slice().to_vec();
    }
    pixmap.data_as_u8_slice().to_vec()
}
