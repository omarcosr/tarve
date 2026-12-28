//! Shadows and `filter`, as HTML's drawing model has them: an op drawn with either is drawn
//! alone first, on transparent pixels of its own (image A); the filter's functions turn A into
//! B in order; B's alpha, offset and blurred, casts the shadow; then the shadow and B are drawn
//! on the bitmap, each as the op would be, one after the other. An op with neither draws
//! straight on the bitmap. A is drawn only where B shows on the bitmap and where it casts the
//! shadow that lands there (`Effects::plan`). Blurs stop where Chromium's do: σ 128 for a
//! shadow, Skia's 532 for `filter`.
//!
//! `SHADOW` payload: the shadow's RGBA, its blur (`shadowBlur`), its x and y offsets; it shows
//! when its colour is not transparent and it is blurred or offset. `FILTER` payload: a function
//! count (0: `none`), then each function, a kind word (`kind`) and its numbers: blur (σ),
//! brightness, contrast, grayscale, hue-rotate (degrees), invert, opacity, saturate, sepia (the
//! amount), drop-shadow (x, y, σ, RGBA). Offsets and blurs are bitmap pixels whatever the
//! transform, as HTML says.
use super::*;
pub(crate) use crate::paint::FilterStep as Filter;
use crate::paint::{ColorFunction, recolor};
use vello::kurbo::Vec2;

/// `FILTER` function kinds.
mod kind {
    pub const BLUR: u32 = 1;
    pub const BRIGHTNESS: u32 = 2;
    pub const CONTRAST: u32 = 3;
    pub const GRAYSCALE: u32 = 4;
    pub const HUE_ROTATE: u32 = 5;
    pub const INVERT: u32 = 6;
    pub const OPACITY: u32 = 7;
    pub const SATURATE: u32 = 8;
    pub const SEPIA: u32 = 9;
    pub const DROP_SHADOW: u32 = 10;
}

/// From this σ a blur is SVG's three box blurs: as cheap whatever the σ, within a percent.
const EXACT_SIGMA: f64 = 8.0;
/// The most Chromium blurs a canvas shadow: a `shadowBlur` past 256 blurs as 256 does.
const MAX_SHADOW_SIGMA: f64 = 128.0;
/// The most Skia blurs (`SkBlurImageFilter`'s `kMaxSigma`), and so Chromium's `filter`.
const MAX_FILTER_SIGMA: f64 = 532.0;

/// A shadow that shows.
#[derive(Clone, Copy)]
pub(super) struct Shadow {
    color: Color,
    offset: Vec2,
    /// Half the blur, as HTML says, up to `MAX_SHADOW_SIGMA`.
    sigma: f64,
}

/// The shadow, filter and compositing a list's ops draw with.
#[derive(Default)]
pub(super) struct Effects {
    pub shadow: Option<Shadow>,
    pub filters: Vec<Filter>,
    pub composite: BlendMode,
}

/// The bitmap pixels an op with effects is drawn alone on (`Effects::plan`).
#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    /// Once, for its shadow if it has one and for itself.
    Once(Rect),
    /// For its shadow, then again for itself.
    Apart { casts: Rect, shows: Rect },
}

/// How far a blur of deviation `sigma` spreads a pixel (`Passes` reach no further).
fn spread(sigma: f64) -> f64 {
    (3.0 * sigma).ceil()
}

/// Where the shadow of what covers `rect` lands, moved by `offset` and blurred by `sigma`, with
/// a pixel more for sampling between pixels.
fn landing(rect: Rect, offset: Vec2, sigma: f64) -> Rect {
    let reach = spread(sigma) + 1.0;
    (rect + offset).inflate(reach, reach)
}

/// The box around two areas, either of which may be empty.
fn join(a: Rect, b: Rect) -> Rect {
    if a.is_zero_area() {
        b
    } else if b.is_zero_area() {
        a
    } else {
        a.union(b)
    }
}

impl Effects {
    /// What an op that covers `covered` is drawn alone on, for what it shows on `bitmap`: where
    /// B shows there, and where B casts the shadow that lands there (`cast`). Once on the box
    /// around both, unless that holds more pixels than the two apart: an op reaching from the
    /// bitmap to its far shadow then costs what of each reaches the bitmap, not the pixels
    /// between.
    pub(super) fn plan(&self, covered: Rect, bitmap: Rect) -> Plan {
        let shows = self.region(covered, bitmap);
        let Some(shadow) = self.shadow else {
            return Plan::Once(shows);
        };
        let casts = self.region(covered, landing(bitmap, -shadow.offset, shadow.sigma));
        let both = join(shows, casts);
        if both.area() <= shows.area() + casts.area() {
            Plan::Once(both)
        } else {
            Plan::Apart { casts, shows }
        }
    }

    /// What an op that covers `covered` is drawn alone on for B's pixels on `needed`: after
    /// each step (the op, then each filter function), where what the steps so far drew meets
    /// what the later ones need, so that an offset or a blur costs only what reaches `needed`.
    fn region(&self, covered: Rect, mut needed: Rect) -> Rect {
        // What each step's result is needed for, the last step's first.
        let mut needs = vec![needed];
        for filter in self.filters.iter().rev() {
            needed = match *filter {
                Filter::Blur(sigma) => needed.inflate(spread(sigma), spread(sigma)),
                Filter::Matrix(_) => needed,
                Filter::DropShadow { offset, sigma, .. } => {
                    join(needed, landing(needed, -offset, sigma))
                }
            };
            needs.push(needed);
        }
        let mut drawn = covered;
        let mut region = drawn.intersect(needed);
        for (filter, needed) in self.filters.iter().zip(needs.iter().rev().skip(1)) {
            drawn = match *filter {
                Filter::Blur(sigma) => drawn.inflate(spread(sigma), spread(sigma)),
                Filter::Matrix(_) => drawn,
                Filter::DropShadow { offset, sigma, .. } => {
                    join(drawn, landing(drawn, offset, sigma))
                }
            };
            region = join(region, drawn.intersect(*needed));
        }
        region
    }
}

/// The context an op with effects is drawn alone on (made at the first), with resources of its
/// own: rendering it must not age the glyphs the bitmap's context still draws.
#[derive(Default)]
pub(crate) struct Alone {
    context: Option<RenderContext>,
    resources: Resources,
}

impl Reader<'_> {
    /// A `SHADOW` op's payload: the shadow, `None` when it does not show.
    pub(super) fn shadow(&mut self) -> Result<Option<Shadow>, String> {
        let color = self.color()?;
        let blur = self.number()?;
        Shadow::new(color, blur, Vec2::new(self.number()?, self.number()?))
    }

    /// A `FILTER` op's payload: its functions, in order.
    pub(super) fn filters(&mut self) -> Result<Vec<Filter>, String> {
        let count = self.word()?;
        let mut filters = Vec::new();
        for _ in 0..count {
            let kind = self.word()?;
            filters.push(match kind {
                kind::DROP_SHADOW => {
                    let (x, y, sigma) = (self.number()?, self.number()?, self.number()?);
                    drop_shadow(x, y, sigma, self.color()?)?
                }
                kind => filter(kind, self.number()?)?,
            });
        }
        Ok(filters)
    }
}

impl Shadow {
    /// A `SHADOW` op's shadow, `None` when it does not show.
    pub(super) fn new(color: Color, blur: f64, offset: Vec2) -> Result<Option<Self>, String> {
        if blur < 0.0 {
            return Err("Canvas shadow blur is negative".into());
        }
        let shows = color.components[3] > 0.0 && (blur > 0.0 || offset != Vec2::ZERO);
        Ok(shows.then_some(Self {
            color,
            offset,
            sigma: (blur / 2.0).min(MAX_SHADOW_SIGMA),
        }))
    }
}

/// A number that is not negative.
fn length(value: f64) -> Result<f64, String> {
    if value < 0.0 {
        return Err("Canvas filter holds a negative amount".into());
    }
    Ok(value)
}

/// A `FILTER` function of one number (all but drop-shadow).
fn filter(kind: u32, value: f64) -> Result<Filter, String> {
    Ok(match kind {
        kind::BLUR => Filter::Blur(length(value)?.min(MAX_FILTER_SIGMA)),
        kind::HUE_ROTATE => Filter::Matrix(ColorFunction::HueRotate.matrix(value as f32)),
        kind::BRIGHTNESS..=kind::SEPIA => {
            let function = match kind {
                kind::BRIGHTNESS => ColorFunction::Brightness,
                kind::CONTRAST => ColorFunction::Contrast,
                kind::GRAYSCALE => ColorFunction::Grayscale,
                kind::INVERT => ColorFunction::Invert,
                kind::OPACITY => ColorFunction::Opacity,
                kind::SATURATE => ColorFunction::Saturate,
                _ => ColorFunction::Sepia,
            };
            Filter::Matrix(function.matrix(length(value)? as f32))
        }
        other => return Err(format!("Unknown canvas filter {other}")),
    })
}

fn drop_shadow(x: f64, y: f64, sigma: f64, color: Color) -> Result<Filter, String> {
    Ok(Filter::DropShadow {
        offset: Vec2::new(x, y),
        sigma: length(sigma)?.min(MAX_FILTER_SIGMA),
        color,
    })
}

/// A drawing's `filter` function, as a `FILTER` op's would be read.
#[cfg(feature = "rust-host")]
pub(super) fn typed_filter(function: &typed::CanvasFilter) -> Result<Filter, String> {
    use typed::CanvasFilter as F;
    let number = |value: f32| {
        if value.is_finite() {
            Ok(f64::from(value))
        } else {
            Err("Canvas drawing holds a number that is not finite".to_string())
        }
    };
    let (kind, value) = match *function {
        F::DropShadow { x, y, sigma, rgba } => {
            return drop_shadow(number(x)?, number(y)?, number(sigma)?, super::color(rgba));
        }
        F::Blur(value) => (kind::BLUR, value),
        F::Brightness(value) => (kind::BRIGHTNESS, value),
        F::Contrast(value) => (kind::CONTRAST, value),
        F::Grayscale(value) => (kind::GRAYSCALE, value),
        F::HueRotate(value) => (kind::HUE_ROTATE, value),
        F::Invert(value) => (kind::INVERT, value),
        F::Opacity(value) => (kind::OPACITY, value),
        F::Saturate(value) => (kind::SATURATE, value),
        F::Sepia(value) => (kind::SEPIA, value),
    };
    filter(kind, number(value)?)
}

/// What a stroke of `path` (bitmap pixels) with the pen `style` under `ctm` covers, or more.
pub(super) fn stroke_bounds(path: &BezPath, style: &Stroke, ctm: Affine) -> Rect {
    let [a, b, c, d, _, _] = ctm.as_coeffs();
    let scale = (a * a + b * b + c * c + d * d).sqrt();
    let reach = style.width / 2.0 * style.miter_limit.max(std::f64::consts::SQRT_2) * scale;
    path.bounding_box().inflate(reach, reach)
}

/// `path` under the transform `Drawing::with_effects` draws an op under.
pub(super) fn moved(path: &BezPath, base: Affine) -> std::borrow::Cow<'_, BezPath> {
    if base == Affine::IDENTITY {
        std::borrow::Cow::Borrowed(path)
    } else {
        std::borrow::Cow::Owned(base * path)
    }
}

impl Drawing<'_, '_> {
    /// What a `TEXT` op covers, or more, in bitmap pixels.
    pub(super) fn text_bounds(&mut self, ctm: Affine, text: &TextOp<'_>) -> Rect {
        let layout = self.cache.layout(self.shaper, text.font, text.text);
        let place = text_place(&layout, ctm, text);
        // Ink reaches past the line box by less than the font size.
        let margin = f64::from(text.font.size) + text.line_width;
        let line = Rect::new(
            0.0,
            0.0,
            f64::from(layout.width()),
            f64::from(layout.height()),
        );
        place.transform_rect_bbox(line.inflate(margin, margin))
    }

    /// Draws an op: `draw` draws it under the transform it is given, before its own. With a
    /// shadow or a filter, the op draws alone, on contexts of its own that cover what of it its
    /// effects show on the bitmap (`Effects::plan`; `bounds`: what it covers, in bitmap pixels),
    /// then its shadow and it are drawn on the bitmap, each composited on its own.
    pub(super) fn with_effects(
        &mut self,
        bounds: impl FnOnce(&mut Self) -> Rect,
        mut draw: impl FnMut(&mut Self, Affine),
    ) {
        if self.effects.shadow.is_none() && self.effects.filters.is_empty() {
            draw(self, Affine::IDENTITY);
            return;
        }
        let covered = bounds(self).inflate(2.0, 2.0);
        match self.effects.plan(covered, self.bitmap()) {
            Plan::Once(region) => {
                let Some((drawn, region)) = self.alone(region, &mut draw) else {
                    return;
                };
                if let Some(shadow) = self.effects.shadow {
                    self.shadow(shadow, Some((&drawn, region)));
                }
                self.composite(drawn, region);
            }
            Plan::Apart { casts, shows } => {
                let casting = self.alone(casts, &mut draw);
                if let Some(shadow) = self.effects.shadow {
                    self.shadow(
                        shadow,
                        casting.as_ref().map(|(drawn, region)| (drawn, *region)),
                    );
                }
                if let Some((drawn, region)) = self.alone(shows, &mut draw) {
                    self.composite(drawn, region);
                }
            }
        }
    }

    fn bitmap(&self) -> Rect {
        Rect::new(
            0.0,
            0.0,
            f64::from(self.context.width()),
            f64::from(self.context.height()),
        )
    }

    /// `draw` drawn alone, on transparent pixels over `shown` (bitmap pixels, out to whole ones,
    /// up to `MAX_SIDE` a side), then through the filter: B, and the bitmap pixels it covers.
    /// `None` when that is no whole pixel, or B does not fit in memory.
    fn alone(
        &mut self,
        shown: Rect,
        draw: &mut impl FnMut(&mut Self, Affine),
    ) -> Option<(Pixmap, Rect)> {
        let (x0, y0) = (shown.x0.floor(), shown.y0.floor());
        // As a bitmap's: vello_cpu's u16 tile and span arithmetic overflows near u16::MAX.
        let most = f64::from(MAX_SIDE);
        let region = Rect::new(
            x0,
            y0,
            shown.x1.ceil().min(x0 + most),
            shown.y1.ceil().min(y0 + most),
        );
        if !(region.width() >= 1.0 && region.height() >= 1.0) {
            return None;
        }
        let (width, height) = (region.width() as u16, region.height() as u16);
        let mut context = self.alone.context.take().unwrap_or_else(|| {
            RenderContext::new_with(
                width,
                height,
                vello_cpu::RenderSettings {
                    num_threads: 0,
                    ..Default::default()
                },
            )
        });
        context.reset_and_resize(width, height);
        std::mem::swap(self.context, &mut context);
        std::mem::swap(self.resources, &mut self.alone.resources);
        draw(self, Affine::translate(-region.origin().to_vec2()));
        std::mem::swap(self.context, &mut context);
        std::mem::swap(self.resources, &mut self.alone.resources);
        let mut drawn = blank(width, height).ok();
        if let Some(drawn) = &mut drawn {
            context.flush();
            context.render_with(
                drawn,
                &mut self.alone.resources,
                RasterizerSettings {
                    render_mode: RenderMode::OptimizeQuality,
                    target_init: TargetInit::Clear(AlphaColor::TRANSPARENT),
                    ..Default::default()
                },
            );
        }
        self.alone.context = Some(context);
        let drawn = drawn?;
        if self.effects.filters.is_empty() {
            return Some((drawn, region));
        }
        Some((filtered(&drawn, &self.effects.filters)?, region))
    }

    /// Draws the shadow B casts (`drawn`: B, and the bitmap pixels it covers) on the bitmap.
    /// The op's layer (`begin_composite`) composites the shadow alone; B gets another.
    fn shadow(&mut self, shadow: Shadow, drawn: Option<(&Pixmap, Rect)>) {
        let bitmap = self.bitmap();
        if let Some((drawn, region)) = drawn
            && let Some((pixels, at)) = cast(drawn, region, shadow, bitmap)
        {
            self.composite(pixels, at);
        }
        let mode = self.effects.composite;
        if mode != BlendMode::default() {
            end_composite(self.context, mode);
            begin_composite(self.context, mode, bitmap);
        }
    }

    /// Draws `pixels` on the bitmap at `region`.
    fn composite(&mut self, pixels: Pixmap, region: Rect) {
        let shown = region.intersect(self.bitmap());
        let context = &mut *self.context;
        if shown.is_zero_area() {
            return;
        }
        context.set_transform(Affine::IDENTITY);
        context.set_paint(picture(Arc::new(pixels)));
        context.set_paint_transform(Affine::translate(region.origin().to_vec2()));
        context.fill_rect(&shown);
        context.reset_paint_transform();
    }
}

/// `len` zeros, `None` when they do not fit in memory.
fn zeros(len: usize) -> Option<Vec<f32>> {
    let mut values = Vec::new();
    values.try_reserve_exact(len).ok()?;
    values.resize(len, 0.0);
    Some(values)
}

fn byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Premultiplied channels in 0..1 as a pixmap, each colour no more than its alpha.
fn pixmap(channels: &[f32], width: u16, height: u16) -> Pixmap {
    let mut bytes = Vec::with_capacity(channels.len());
    for pixel in channels.as_chunks::<4>().0 {
        let alpha = byte(pixel[3]);
        bytes.extend([
            byte(pixel[0]).min(alpha),
            byte(pixel[1]).min(alpha),
            byte(pixel[2]).min(alpha),
            alpha,
        ]);
    }
    Pixmap::from_parts(
        bytes,
        width,
        height,
        PixelMetadata::new(ImageAlphaType::AlphaPremultiplied, true),
    )
}

/// `drawn` through the filter functions, in order.
pub(crate) fn filtered(drawn: &Pixmap, filters: &[Filter]) -> Option<Pixmap> {
    let (width, height) = (drawn.width(), drawn.height());
    let (w, h) = (usize::from(width), usize::from(height));
    let bytes = drawn.data_as_u8_slice();
    let mut channels = zeros(bytes.len())?;
    for (channel, byte) in channels.iter_mut().zip(bytes) {
        *channel = f32::from(*byte) / 255.0;
    }
    for filter in filters {
        match filter {
            Filter::Blur(sigma) => blur(&mut channels, w, h, 4, *sigma),
            Filter::Matrix(matrix) => recolour(&mut channels, matrix),
            Filter::DropShadow {
                offset,
                sigma,
                color,
            } => {
                let mut alpha = zeros(w * h)?;
                for (value, pixel) in alpha.iter_mut().zip(channels.as_chunks::<4>().0) {
                    *value = pixel[3];
                }
                let shade = shaded(&alpha, (w, h), (w, h), *offset, *sigma)?;
                let shadow = color.premultiply().components;
                for (pixel, coverage) in channels.as_chunks_mut::<4>().0.iter_mut().zip(shade) {
                    let under = 1.0 - pixel[3];
                    for (channel, value) in pixel.iter_mut().zip(shadow) {
                        *channel += value * coverage * under;
                    }
                }
            }
        }
    }
    Some(pixmap(&channels, width, height))
}

/// The shadow `drawn` (B, at `region` of the bitmap) casts, and the bitmap pixels it is for: its
/// alpha, offset and blurred, in the shadow's colour, where it lands on `bitmap` and as far
/// past it as the blur reads. `None` when none of it lands there, or it does not fit in memory.
fn cast(drawn: &Pixmap, region: Rect, shadow: Shadow, bitmap: Rect) -> Option<(Pixmap, Rect)> {
    let reach = spread(shadow.sigma) + 1.0;
    let lands =
        landing(region, shadow.offset, shadow.sigma).intersect(bitmap.inflate(reach, reach));
    let at = Rect::new(
        lands.x0.floor(),
        lands.y0.floor(),
        lands.x1.ceil(),
        lands.y1.ceil(),
    );
    if at.is_zero_area() {
        return None;
    }
    let (width, height) = (
        u16::try_from(at.width() as u64).ok()?,
        u16::try_from(at.height() as u64).ok()?,
    );
    let from = (usize::from(drawn.width()), usize::from(drawn.height()));
    let mut alpha = zeros(from.0 * from.1)?;
    for (value, pixel) in alpha
        .iter_mut()
        .zip(drawn.data_as_u8_slice().as_chunks::<4>().0)
    {
        *value = f32::from(pixel[3]) / 255.0;
    }
    // The offset from B's pixels to these.
    let moved = shadow.offset - (at.origin() - region.origin());
    let to = (usize::from(width), usize::from(height));
    let shade = shaded(&alpha, from, to, moved, shadow.sigma)?;
    let colour = shadow.color.premultiply().components;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(shade.len() * 4).ok()?;
    for coverage in shade {
        let alpha = byte(colour[3] * coverage);
        bytes.extend([
            byte(colour[0] * coverage).min(alpha),
            byte(colour[1] * coverage).min(alpha),
            byte(colour[2] * coverage).min(alpha),
            alpha,
        ]);
    }
    let metadata = PixelMetadata::new(ImageAlphaType::AlphaPremultiplied, true);
    Some((Pixmap::from_parts(bytes, width, height, metadata), at))
}

/// Applies a colour matrix to premultiplied pixels, on their straight colours.
fn recolour(channels: &mut [f32], matrix: &[[f32; 5]; 4]) {
    for pixel in channels.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        if alpha <= 0.0 {
            continue;
        }
        let straight = [pixel[0] / alpha, pixel[1] / alpha, pixel[2] / alpha, alpha];
        let out = recolor(matrix, straight);
        let alpha = out[3];
        *pixel = [out[0] * alpha, out[1] * alpha, out[2] * alpha, alpha];
    }
}

/// `alpha` (`from`: its width and height) moved by `offset`, sampled between pixels where it is
/// not whole, then blurred, on `to` pixels whose first is `alpha`'s first.
fn shaded(
    alpha: &[f32],
    from: (usize, usize),
    (width, height): (usize, usize),
    offset: Vec2,
    sigma: f64,
) -> Option<Vec<f32>> {
    let mut out = zeros(width * height)?;
    let (whole_x, whole_y) = (offset.x.floor(), offset.y.floor());
    let (tx, ty) = ((offset.x - whole_x) as f32, (offset.y - whole_y) as f32);
    let at = |x: i64, y: i64| match (usize::try_from(x), usize::try_from(y)) {
        (Ok(x), Ok(y)) if x < from.0 && y < from.1 => alpha[y * from.0 + x],
        _ => 0.0,
    };
    for (index, value) in out.iter_mut().enumerate() {
        // What lands on (x, y) came from (x, y) - offset, between the pixel there and the one before.
        let x = (index % width) as i64 - whole_x as i64;
        let y = (index / width) as i64 - whole_y as i64;
        let row = |y| (1.0 - tx) * at(x, y) + tx * at(x - 1, y);
        *value = (1.0 - ty) * row(y) + ty * row(y - 1);
    }
    blur(&mut out, width, height, 1, sigma);
    Some(out)
}

/// Blurs rows of `width` pixels of `channels` interleaved channels by the Gaussian of deviation
/// `sigma`, transparent past the edges.
fn blur(values: &mut [f32], width: usize, height: usize, channels: usize, sigma: f64) {
    if sigma <= 0.0 || width == 0 || height == 0 {
        return;
    }
    let passes = Passes::new(sigma);
    let (mut line, mut scratch) = (Vec::new(), Vec::new());
    for row in values.chunks_exact_mut(width * channels) {
        line.clear();
        line.extend_from_slice(row);
        passes.run(&mut line, &mut scratch, channels);
        row.copy_from_slice(&line);
    }
    for x in 0..width {
        line.clear();
        for y in 0..height {
            let at = (y * width + x) * channels;
            line.extend_from_slice(&values[at..at + channels]);
        }
        passes.run(&mut line, &mut scratch, channels);
        for (y, pixel) in line.chunks_exact(channels).enumerate() {
            let at = (y * width + x) * channels;
            values[at..at + channels].copy_from_slice(pixel);
        }
    }
}

/// One axis of a blur: the Gaussian's weights, or three box blurs (how far each reaches left and
/// right).
enum Passes {
    Kernel(Vec<f32>),
    Boxes([(usize, usize); 3]),
}

impl Passes {
    fn new(sigma: f64) -> Self {
        if sigma < EXACT_SIGMA {
            let radius = (3.0 * sigma).ceil() as usize;
            let weights: Vec<f64> = (0..=2 * radius)
                .map(|index| {
                    let distance = index as f64 - radius as f64;
                    (-distance * distance / (2.0 * sigma * sigma)).exp()
                })
                .collect();
            let sum: f64 = weights.iter().sum();
            return Self::Kernel(weights.iter().map(|weight| (weight / sum) as f32).collect());
        }
        // SVG's: three of size d centred when d is odd; else one centred half a pixel to the
        // left, one half a pixel to the right, and one of size d + 1.
        let size = (sigma * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5).floor() as usize;
        let half = size / 2;
        Self::Boxes(if size % 2 == 1 {
            [(half, half); 3]
        } else {
            [(half, half - 1), (half - 1, half), (half, half)]
        })
    }

    /// Blurs `line` (pixels of `channels` channels) in place; `scratch` takes each pass.
    fn run(&self, line: &mut Vec<f32>, scratch: &mut Vec<f32>, channels: usize) {
        let len = line.len() / channels;
        match self {
            Self::Kernel(weights) => {
                let radius = weights.len() / 2;
                scratch.clear();
                scratch.resize(line.len(), 0.0);
                for x in 0..len {
                    let out = &mut scratch[x * channels..(x + 1) * channels];
                    for source in x.saturating_sub(radius)..=(x + radius).min(len - 1) {
                        let weight = weights[source + radius - x];
                        for (value, channel) in out
                            .iter_mut()
                            .zip(&line[source * channels..(source + 1) * channels])
                        {
                            *value += weight * channel;
                        }
                    }
                }
                std::mem::swap(line, scratch);
            }
            Self::Boxes(boxes) => {
                for &(left, right) in boxes {
                    scratch.clear();
                    scratch.resize(line.len(), 0.0);
                    let scale = 1.0 / (left + right + 1) as f32;
                    for channel in 0..channels {
                        let value = |x: usize| line[x * channels + channel];
                        let mut sum: f32 = (0..=right.min(len - 1)).map(value).sum();
                        for x in 0..len {
                            scratch[x * channels + channel] = sum * scale;
                            if x + 1 + right < len {
                                sum += value(x + 1 + right);
                            }
                            if x >= left {
                                sum -= value(x - left);
                            }
                        }
                    }
                    std::mem::swap(line, scratch);
                }
            }
        }
    }
}
