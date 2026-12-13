//! `imageSmoothingEnabled` and `imageSmoothingQuality`: how `drawImage` and patterns sample their
//! images, as Chromium's CPU canvas does. An `IMAGE` op's second header byte, and the second byte
//! of a pattern's repetition word, hold it (`Sampling::new`): the quality in bits 0 and 1 (0 low,
//! 1 medium, 2 high, 3 unsmoothed), and bit 2 when the image was decoded from a file.
//!
//! Chromium draws an image decoded from a file through its decode cache
//! (`cc::SoftwareImageDecodeCache`): shown at half its size or less, it is decoded at the smallest
//! mip level that still covers what it shows, then sampled bilinearly whatever the quality. It
//! samples a canvas or an `ImageBitmap` as the quality says (`cc::PaintFlags`): `low`
//! bilinearly, `medium` and `high` from Skia's mipmaps, between the two levels nearest the scale,
//! and `high` drawn larger on both axes by a Mitchell cubic. Unsmoothed, each takes the pixel
//! nearest each sample.
use super::*;
use vello_cpu::peniko::Extend;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quality {
    Low,
    Medium,
    High,
    Nearest,
}

/// How an `IMAGE` op or a pattern samples its image.
#[derive(Clone, Copy)]
pub(super) struct Sampling {
    quality: Quality,
    /// Decoded from a file: Chromium draws it through its decode cache.
    decoded: bool,
}

/// The pixels an image paints with.
pub(super) enum Sampled {
    /// vello_cpu samples `pixmap` (`to_image`: its pixels to the image's) with `quality`.
    Direct {
        pixmap: Arc<Pixmap>,
        to_image: Affine,
        quality: ImageQuality,
    },
    /// Two mip levels of an image of `base` pixels, blended `weight` of the way to `lower`.
    Blend {
        upper: Arc<Pixmap>,
        lower: Arc<Pixmap>,
        weight: f32,
        base: (f64, f64),
    },
}

impl Sampling {
    pub(super) fn new(byte: u8) -> Result<Self, String> {
        if byte > 7 {
            return Err(format!("Unknown canvas image sampling {byte}"));
        }
        let quality = match byte & 3 {
            0 => Quality::Low,
            1 => Quality::Medium,
            2 => Quality::High,
            _ => Quality::Nearest,
        };
        Ok(Self {
            quality,
            decoded: byte & 4 != 0,
        })
    }

    /// As a pattern's shader samples: never by a cubic, so `high` as `medium`
    /// (`PaintShader::GetSkShader`).
    pub(super) fn shader(self) -> Self {
        let quality = match self.quality {
            Quality::High => Quality::Medium,
            quality => quality,
        };
        Self { quality, ..self }
    }

    /// The pixels Chromium samples `source` with inside `src` (its pixels) drawn through
    /// `to_device` (its pixels to the bitmap's); its decode cache takes the scale from
    /// `measured`. `None` when it draws nothing.
    pub(super) fn sampled(
        self,
        source: &CanvasImage,
        pictures: &mut StdHashMap<String, CpuCachedImage>,
        used: &mut HashSet<String>,
        src: Rect,
        to_device: Affine,
        measured: Affine,
    ) -> Option<Sampled> {
        let base = crate::paint::cached_cpu_pixmap(pictures, used, &source.key, &source.image)?;
        let direct = |pixmap, quality| Sampled::Direct {
            pixmap,
            to_image: Affine::IDENTITY,
            quality,
        };
        match self.quality {
            Quality::Nearest => Some(direct(base, ImageQuality::Low)),
            _ if self.decoded => decode_cached(base, source, pictures, used, src, measured),
            Quality::Low => Some(direct(base, ImageQuality::Medium)),
            Quality::High if column_lengths(to_device).is_some_and(|(x, y)| x > 1.0 && y > 1.0) => {
                Some(direct(base, ImageQuality::High))
            }
            Quality::Medium | Quality::High => mipmapped(base, source, pictures, used, to_device),
        }
    }
}

/// Chromium's decode cache: `src` rounded out to whole pixels inside the image, decoded at the
/// smallest mip level (sides halved and rounded up per level) that still covers the pixels
/// `measured` shows it at, when that is under its size; sampled bilinearly. `None` when it shows
/// under half a pixel.
fn decode_cached(
    base: Arc<Pixmap>,
    source: &CanvasImage,
    pictures: &mut StdHashMap<String, CpuCachedImage>,
    used: &mut HashSet<String>,
    src: Rect,
    measured: Affine,
) -> Option<Sampled> {
    let (width, height) = (base.width(), base.height());
    let whole = Rect::new(
        src.x0.floor().max(0.0),
        src.y0.floor().max(0.0),
        src.x1.ceil().min(f64::from(width)),
        src.y1.ceil().min(f64::from(height)),
    );
    if whole.x0 >= whole.x1 || whole.y0 >= whole.y1 {
        return None;
    }
    let original = |base| Sampled::Direct {
        pixmap: base,
        to_image: Affine::IDENTITY,
        quality: ImageQuality::Medium,
    };
    let Some((scale_x, scale_y)) = drawn_scale(measured) else {
        return Some(original(base));
    };
    let (x, y) = (whole.x0 as u16, whole.y0 as u16);
    let (columns, rows) = (whole.width() as u32, whole.height() as u32);
    let shown = |side: u32, scale: f32| (side as f32 * scale.abs() + 0.5).floor() as u32;
    let target = (shown(columns, scale_x), shown(rows, scale_y));
    if target.0 == 0 || target.1 == 0 {
        return None;
    }
    let level = mip_level((columns, rows), target);
    if level == 0 {
        return Some(original(base));
    }
    let size = mip_size((columns, rows), level);
    let size = (size.0 as u16, size.1 as u16);
    let key = format!(
        "{}\u{1}{x},{y},{columns}x{rows}\u{1}{}x{}",
        source.key, size.0, size.1
    );
    let pixmap = crate::paint::cached_cpu_derived(pictures, used, &key, &source.image, || {
        if (columns, rows) == (u32::from(width), u32::from(height)) {
            Some(decoded(&base, size))
        } else {
            Some(decoded(&subset(&base, (x, y), (columns, rows)), size))
        }
    })?;
    Some(Sampled::Direct {
        pixmap,
        to_image: Affine::translate((whole.x0, whole.y0))
            * Affine::scale_non_uniform(
                f64::from(columns) / f64::from(size.0),
                f64::from(rows) / f64::from(size.1),
            ),
        quality: ImageQuality::Medium,
    })
}

/// Skia's linear-mipmap sampling (`SkMipmapAccessor`): the level the scale `to_device` shows
/// the image at, blended with the next by the fraction past it.
fn mipmapped(
    base: Arc<Pixmap>,
    source: &CanvasImage,
    pictures: &mut StdHashMap<String, CpuCachedImage>,
    used: &mut HashSet<String>,
    to_device: Affine,
) -> Option<Sampled> {
    let size = (f64::from(base.width()), f64::from(base.height()));
    let bilinear = |pixmap: Arc<Pixmap>| Sampled::Direct {
        to_image: Affine::scale_non_uniform(
            size.0 / f64::from(pixmap.width()),
            size.1 / f64::from(pixmap.height()),
        ),
        pixmap,
        quality: ImageQuality::Medium,
    };
    let level = invert(to_device)
        .and_then(column_lengths)
        .map_or(-1.0, |(x, y)| skia_level(1.0 / x, 1.0 / y));
    let count = base.width().max(base.height()).ilog2();
    if level <= 0.0 || level.floor() as u32 > count {
        return Some(bilinear(base));
    }
    let number = level.floor() as u32;
    let weight = level - number as f32;
    let upper = mip(&base, source, pictures, used, number)?;
    if weight > 0.0 && number < count {
        let lower = mip(&base, source, pictures, used, number + 1)?;
        return Some(Sampled::Blend {
            upper,
            lower,
            weight,
            base: size,
        });
    }
    Some(bilinear(upper))
}

/// Skia's mip level `level` of `base` (0: `base` itself), each level the last one `halved`,
/// kept while the image is.
fn mip(
    base: &Arc<Pixmap>,
    source: &CanvasImage,
    pictures: &mut StdHashMap<String, CpuCachedImage>,
    used: &mut HashSet<String>,
    level: u32,
) -> Option<Arc<Pixmap>> {
    let mut pixmap = base.clone();
    for at in 1..=level {
        let key = format!("{}\u{2}{at}", source.key);
        let next = crate::paint::cached_cpu_derived(pictures, used, &key, &source.image, || {
            Some(halved(&pixmap))
        })?;
        pixmap = next;
    }
    Some(pixmap)
}

/// `SkMipmap::ComputeLevel`: how many levels down an image shown at the scales `x` and `y` is,
/// by their geometric mean (Chromium builds Skia with `SK_SUPPORT_LEGACY_ANISOTROPIC_MIPMAP_SCALE`),
/// less Skia's half-level sharpening bias; 0 or less for its own pixels.
fn skia_level(x: f32, y: f32) -> f32 {
    let scale = (x * y).sqrt();
    if !(scale > 0.0 && scale < 1.0) {
        return -1.0;
    }
    (-scale.log2() - 0.5).max(0.0)
}

/// The scale Chromium's `cc::DrawImage` takes from `matrix`: its diagonal when it does not skew,
/// else its columns' lengths; `None` when those flatten it.
fn drawn_scale(matrix: Affine) -> Option<(f32, f32)> {
    let [a, b, c, d, _, _] = matrix.as_coeffs();
    if b == 0.0 && c == 0.0 {
        return Some((a as f32, d as f32));
    }
    column_lengths(matrix)
}

/// `SkMatrix::decomposeScale`: the lengths of `matrix`'s columns, `None` when one is nearly zero.
fn column_lengths(matrix: Affine) -> Option<(f32, f32)> {
    let [a, b, c, d, _, _] = matrix.as_coeffs();
    let (x, y) = (a.hypot(b) as f32, c.hypot(d) as f32);
    let near_zero = 1.0 / 4096.0;
    (x.is_finite() && y.is_finite() && x > near_zero && y > near_zero).then_some((x, y))
}

/// `cc::MipMapUtil::GetLevelForSize`: the last mip level of an image of `size` whose sides all
/// still cover `target`.
fn mip_level(size: (u32, u32), target: (u32, u32)) -> u32 {
    let mut level = 0;
    loop {
        let (width, height) = mip_size(size, level + 1);
        if width < target.0 || height < target.1 || mip_size(size, level) == (1, 1) {
            return level;
        }
        level += 1;
    }
}

/// `cc::MipMapUtil::GetSizeForLevel`: the sides halved `level` times, rounded up.
fn mip_size((width, height): (u32, u32), level: u32) -> (u32, u32) {
    let side = |side: u32| ((side + (1 << level) - 1) >> level).max(1);
    (side(width), side(height))
}

/// The `size` pixels of `image` from `at`.
fn subset(image: &Pixmap, at: (u16, u16), size: (u32, u32)) -> Pixmap {
    let width = usize::from(image.width());
    let (x, y) = (usize::from(at.0), usize::from(at.1));
    let (columns, rows) = (size.0 as usize, size.1 as usize);
    let source = image.data_as_u8_slice();
    let mut pixels = Vec::with_capacity(columns * rows * 4);
    for row in y..y + rows {
        pixels.extend_from_slice(&source[(row * width + x) * 4..(row * width + x + columns) * 4]);
    }
    Pixmap::from_parts(
        pixels,
        columns as u16,
        rows as u16,
        PixelMetadata::new(
            ImageAlphaType::AlphaPremultiplied,
            image.may_have_transparency(),
        ),
    )
}

/// `image` at `size` as Chromium's decode cache scales it (`SkPixmap::scalePixels`, medium
/// quality): bilinearly from the Skia mipmap level nearest the scale.
fn decoded(image: &Pixmap, (width, height): (u16, u16)) -> Pixmap {
    let (from_width, from_height) = (image.width(), image.height());
    let level = skia_level(
        f32::from(width) / f32::from(from_width),
        f32::from(height) / f32::from(from_height),
    );
    let mut level = if level > 0.0 {
        (level + 0.5).floor() as u32
    } else {
        0
    };
    if level > from_width.max(from_height).ilog2() {
        level = 0;
    }
    let mut halves = None;
    for _ in 0..level {
        halves = Some(halved(halves.as_ref().unwrap_or(image)));
    }
    let from = halves.as_ref().unwrap_or(image);
    let (from_width, from_height) = (usize::from(from.width()), usize::from(from.height()));
    let (width, height) = (usize::from(width), usize::from(height));
    if (from_width, from_height) == (width, height) {
        return halves.unwrap_or_else(|| image.clone());
    }
    // Each side's two taps and the second's weight, clamped to the edge.
    let taps = |to: usize, from: usize| -> Vec<(usize, usize, f32)> {
        (0..to)
            .map(|index| {
                let at = (index as f32 + 0.5) * from as f32 / to as f32 - 0.5;
                let first = at.floor();
                let clamp = |tap: f32| tap.clamp(0.0, (from - 1) as f32) as usize;
                (clamp(first), clamp(first + 1.0), at - first)
            })
            .collect()
    };
    let (columns, rows) = (taps(width, from_width), taps(height, from_height));
    let source = from.data_as_u8_slice();
    let mut pixels = Vec::with_capacity(width * height * 4);
    for &(top, bottom, down) in &rows {
        for &(left, right, across) in &columns {
            for channel in 0..4 {
                let at = |x: usize, y: usize| f32::from(source[(y * from_width + x) * 4 + channel]);
                let upper = at(left, top) + (at(right, top) - at(left, top)) * across;
                let lower = at(left, bottom) + (at(right, bottom) - at(left, bottom)) * across;
                pixels.push((upper + (lower - upper) * down + 0.5) as u8);
            }
        }
    }
    Pixmap::from_parts(
        pixels,
        width as u16,
        height as u16,
        PixelMetadata::new(
            ImageAlphaType::AlphaPremultiplied,
            image.may_have_transparency(),
        ),
    )
}

/// `image`'s next Skia mipmap level: its sides halved, rounded down, each pixel the truncated
/// mean of a 2×2 box, or of a 1-2-1 triangle of three along an odd side
/// (`SkMipmapHQDownSampler`).
fn halved(image: &Pixmap) -> Pixmap {
    let (width, height) = (usize::from(image.width()), usize::from(image.height()));
    let (to_width, to_height) = ((width / 2).max(1), (height / 2).max(1));
    let weights = |side: usize| -> &'static [u32] {
        match side {
            1 => &[1],
            side if side % 2 == 1 => &[1, 2, 1],
            _ => &[1, 1],
        }
    };
    let (across, down) = (weights(width), weights(height));
    let total = across.iter().sum::<u32>() * down.iter().sum::<u32>();
    let source = image.data_as_u8_slice();
    let mut pixels = Vec::with_capacity(to_width * to_height * 4);
    for y in 0..to_height {
        for x in 0..to_width {
            for channel in 0..4 {
                let mut sum = 0;
                for (row, weight_y) in down.iter().enumerate() {
                    for (column, weight_x) in across.iter().enumerate() {
                        let at = ((2 * y + row) * width + 2 * x + column) * 4 + channel;
                        sum += u32::from(source[at]) * weight_y * weight_x;
                    }
                }
                pixels.push((sum / total) as u8);
            }
        }
    }
    Pixmap::from_parts(
        pixels,
        to_width as u16,
        to_height as u16,
        PixelMetadata::new(
            ImageAlphaType::AlphaPremultiplied,
            image.may_have_transparency(),
        ),
    )
}

impl Sampled {
    /// The paint that draws these pixels over `area` (bitmap pixels; `to_user`: the image's
    /// pixels to user space, which `ctm` maps to the bitmap's), and its transform to user space.
    /// `sampler` gives the tiling and the alpha. `None` when `area` is empty.
    pub(super) fn paint(
        &self,
        ctm: Affine,
        to_user: Affine,
        area: Rect,
        sampler: ImageSampler,
    ) -> Option<(CpuImage, Affine)> {
        match self {
            Self::Direct {
                pixmap,
                to_image,
                quality,
            } => Some((
                CpuImage {
                    image: CpuImageSource::Pixmap(pixmap.clone()),
                    sampler: ImageSampler {
                        quality: *quality,
                        ..sampler
                    },
                },
                to_user * *to_image,
            )),
            Self::Blend {
                upper,
                lower,
                weight,
                base,
            } => {
                // vello_cpu samples one level: the blend is resampled in the bitmap's pixels.
                let area = Rect::new(
                    area.x0.floor(),
                    area.y0.floor(),
                    area.x1.ceil(),
                    area.y1.ceil(),
                );
                if area.x0 >= area.x1 || area.y0 >= area.y1 {
                    return None;
                }
                let to_image = invert(ctm * to_user)?;
                let extend = (sampler.x_extend, sampler.y_extend);
                let pixels = blended([upper, lower], *weight, *base, to_image, extend, area);
                Some((
                    CpuImage {
                        image: CpuImageSource::Pixmap(Arc::new(pixels)),
                        sampler: ImageSampler {
                            x_extend: Extend::Pad,
                            y_extend: Extend::Pad,
                            quality: ImageQuality::Low,
                            alpha: sampler.alpha,
                        },
                    },
                    invert(ctm)? * Affine::translate((area.x0, area.y0)),
                ))
            }
        }
    }
}

/// `levels` (two mip levels of an image of `base` pixels) blended `weight` of the way to the
/// second, each sampled bilinearly at the centre of each pixel of `area` (whole bitmap pixels;
/// `to_image`: bitmap pixels to the image's), tiled as `extend` says.
fn blended(
    levels: [&Pixmap; 2],
    weight: f32,
    base: (f64, f64),
    to_image: Affine,
    extend: (Extend, Extend),
    area: Rect,
) -> Pixmap {
    let (width, height) = (area.width() as usize, area.height() as usize);
    let mut pixels = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        for column in 0..width {
            let centre = Point::new(area.x0 + column as f64 + 0.5, area.y0 + row as f64 + 0.5);
            let at = to_image * centre;
            let mut colour = [0.0f32; 4];
            for (level, share) in levels.into_iter().zip([1.0 - weight, weight]) {
                let scale = (
                    f64::from(level.width()) / base.0,
                    f64::from(level.height()) / base.1,
                );
                let sample = bilinear(level, (at.x * scale.0, at.y * scale.1), extend);
                for (channel, value) in colour.iter_mut().zip(sample) {
                    *channel += value * share;
                }
            }
            let alpha = (colour[3] + 0.5).clamp(0.0, 255.0) as u8;
            for channel in &colour[..3] {
                pixels.push(((channel + 0.5).clamp(0.0, 255.0) as u8).min(alpha));
            }
            pixels.push(alpha);
        }
    }
    Pixmap::from_parts(
        pixels,
        width as u16,
        height as u16,
        PixelMetadata::new(ImageAlphaType::AlphaPremultiplied, true),
    )
}

/// `level` sampled bilinearly at `(x, y)` (its pixels), its taps tiled as `extend` says.
fn bilinear(level: &Pixmap, (x, y): (f64, f64), extend: (Extend, Extend)) -> [f32; 4] {
    let taps = |at: f64, side: u16, extend: Extend| -> [(usize, f32); 2] {
        let at = at - 0.5;
        let first = at.floor();
        let place = |tap: f64| match extend {
            Extend::Repeat => tap.rem_euclid(f64::from(side)) as usize,
            _ => tap.clamp(0.0, f64::from(side) - 1.0) as usize,
        };
        let fraction = (at - first) as f32;
        [
            (place(first), 1.0 - fraction),
            (place(first + 1.0), fraction),
        ]
    };
    let columns = taps(x, level.width(), extend.0);
    let rows = taps(y, level.height(), extend.1);
    let (data, width) = (level.data_as_u8_slice(), usize::from(level.width()));
    let mut sample = [0.0f32; 4];
    for (row, down) in rows {
        for (column, across) in columns {
            let at = (row * width + column) * 4;
            for (channel, value) in sample.iter_mut().zip(&data[at..at + 4]) {
                *channel += f32::from(*value) * down * across;
            }
        }
    }
    sample
}
