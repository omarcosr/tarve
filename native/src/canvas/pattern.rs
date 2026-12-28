//! `createPattern`: paint kind 3 tiles one of the list's images. Its words: the image index, the
//! repetition (bit 0: across, bit 1: down; neither: `no-repeat`) with how the image samples in
//! its second byte (`sampling`), the pattern's matrix (`setTransform`: pattern space to user
//! space, a to f), then the global alpha. As a gradient does, a pattern lies in the user space of
//! the fill or stroke that paints with it; past its tiles, where it does not repeat, it paints
//! nothing.
use super::sampling::{Sampled, Sampling};
use super::*;
use vello_cpu::peniko::Extend;

/// A pattern paint as its list holds it.
#[derive(Clone, Copy)]
pub(super) struct Pattern {
    pub index: usize,
    repeat_x: bool,
    repeat_y: bool,
    sampling: Sampling,
    matrix: Affine,
    alpha: f32,
}

impl Reader<'_> {
    /// A pattern paint's words, after its kind.
    pub(super) fn pattern(&mut self) -> Result<Pattern, String> {
        let index = self.word()? as usize;
        let [repeat, sampling, rest @ ..] = self.word()?.to_le_bytes();
        if repeat > 3 || rest != [0, 0] {
            return Err(format!("Unknown canvas pattern repetition {repeat}"));
        }
        let sampling = Sampling::new(sampling)?;
        let mut coeffs = [0.0; 6];
        for value in &mut coeffs {
            *value = self.number()?;
        }
        Ok(Pattern::new(
            index,
            (repeat & 1 != 0, repeat & 2 != 0),
            sampling,
            Affine::new(coeffs),
            self.number()? as f32,
        ))
    }
}

impl Pattern {
    /// The image `index` tiled across and down as `repeat` says, sampled with `sampling`,
    /// through `matrix` (pattern space to user space), at `alpha`.
    pub(super) fn new(
        index: usize,
        (repeat_x, repeat_y): (bool, bool),
        sampling: Sampling,
        matrix: Affine,
        alpha: f32,
    ) -> Self {
        Self {
            index,
            repeat_x,
            repeat_y,
            sampling,
            matrix,
            alpha,
        }
    }
}

/// A pattern's tiles as they paint.
pub(super) struct Tiles {
    sampled: Sampled,
    /// The image's pixels to user space.
    pub transform: Affine,
    size: (f64, f64),
    repeat: (bool, bool),
    alpha: f32,
}

impl Pattern {
    /// Its tiles as `ctm` shows them, `None` while they paint nothing (its image not in, or
    /// transparent).
    pub(super) fn tiles(
        &self,
        ctm: Affine,
        images: &[Option<CanvasImage>],
        pictures: &mut StdHashMap<String, CpuCachedImage>,
        used: &mut HashSet<String>,
    ) -> Option<Tiles> {
        let Some(Some(source)) = images.get(self.index) else {
            return None;
        };
        let (width, height) = (source.image.width, source.image.height);
        if self.alpha <= 0.0 || width == 0 || height == 0 {
            return None;
        }
        // Pixels decoded smaller than the image stretch to its size, as `drawImage`'s do.
        let pixels = self.matrix
            * Affine::scale_non_uniform(
                source.natural.0 / f64::from(width),
                source.natural.1 / f64::from(height),
            );
        let size = (f64::from(width), f64::from(height));
        // Chromium's decode cache measures the scale on local × ctm, the reverse of how they map.
        let sampled = self.sampling.shader().sampled(
            source,
            pictures,
            used,
            Rect::new(0.0, 0.0, size.0, size.1),
            ctm * pixels,
            pixels * ctm,
        )?;
        Some(Tiles {
            sampled,
            transform: pixels,
            size,
            repeat: (self.repeat_x, self.repeat_y),
            alpha: self.alpha.min(1.0),
        })
    }
}

impl Drawing<'_, '_> {
    /// A `TEXT` op that `TEXT_PAINT` gave a paint: its glyphs' outlines filled or stroked with it.
    pub(super) fn paint_text(&mut self, ctm: Affine, text: &TextOp<'_>, paint: &Paint<'_>) {
        if text.text.is_empty() {
            return;
        }
        let layout = self.cache.layout(self.shaper, text.font, text.text);
        let stroked = text.flags & TEXT_STROKE != 0;
        let mut outline = glyph_outlines(&layout, self.shaper.outlines, stroked);
        outline.apply_affine(text_place(&layout, ctm, text));
        if stroked {
            self.stroke(ctm, paint, &Stroke::new(text.line_width), &outline);
        } else {
            self.fill(ctm, Fill::NonZero, paint, &outline);
        }
    }
}

impl Tiles {
    /// The paint for the tiles over `area` (bitmap pixels, which `ctm` maps user space to), and
    /// its transform to user space.
    pub(super) fn paint(&self, ctm: Affine, area: Rect) -> Option<(CpuImage, Affine)> {
        let extend = |repeat| if repeat { Extend::Repeat } else { Extend::Pad };
        let sampler = ImageSampler {
            x_extend: extend(self.repeat.0),
            y_extend: extend(self.repeat.1),
            quality: ImageQuality::Medium,
            alpha: self.alpha,
        };
        self.sampled.paint(ctm, self.transform, area, sampler)
    }

    /// Where the tiles do not repeat both ways, clips what `context` draws next to the strip or
    /// the tile they lie on (`device`: the image's pixels to the context's). True when it
    /// pushed a clip, for `pop_clip` after the draw.
    pub(super) fn clip(&self, context: &mut RenderContext, device: Affine) -> bool {
        if self.repeat == (true, true) {
            return false;
        }
        let Some(inverse) = invert(device) else {
            return false;
        };
        let target = Rect::new(
            0.0,
            0.0,
            f64::from(context.width()),
            f64::from(context.height()),
        );
        // A strip runs past what the context covers, in the image's pixels.
        let seen = inverse.transform_rect_bbox(target).inflate(1.0, 1.0);
        let (width, height) = self.size;
        let (repeat_x, repeat_y) = self.repeat;
        let tiles = Rect::new(
            if repeat_x { seen.x0 } else { 0.0 },
            if repeat_y { seen.y0 } else { 0.0 },
            if repeat_x { seen.x1 } else { width },
            if repeat_y { seen.y1 } else { height },
        );
        let mut path = tiles.to_path(0.1);
        path.apply_affine(device);
        context.set_transform(Affine::IDENTITY);
        context.push_clip_path(&path);
        true
    }
}
