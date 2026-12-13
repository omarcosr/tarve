//! Glyphs drawn from cached coverage masks: vello_cpu fills every glyph's outline again each
//! frame (flattening, tiling and strip rendering per glyph), over half the raster time of a
//! frame of many short texts. A glyph run that nothing drawn after it overlaps, outside any
//! layer or clip but whole-pixel rectangles, is instead skipped by the replay and blended into
//! the rendered pixels afterwards from a mask rasterized once per glyph, size and quarter-pixel
//! offset. Anything else (a colour glyph, a rotated run, a run under a later box or inside
//! another clip) stays with vello_cpu.
use super::*;

/// One glyph's coverage, placed relative to its baseline origin.
struct Mask {
    left: i32,
    top: i32,
    width: usize,
    height: usize,
    coverage: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct MaskKey {
    font: u64,
    index: u32,
    size: u32,
    scale: u64,
    /// The variable-font instance (`GlyphMasks::coords_id`).
    coords: u32,
    glyph: u32,
    quarter: u8,
}

// Looked up per glyph of every run blended in.
#[cfg(feature = "fxhash")]
type FastMap<K, V> = rustc_hash::FxHashMap<K, V>;
#[cfg(not(feature = "fxhash"))]
type FastMap<K, V> = HashMap<K, V>;

/// Variable-font instances kept numbered (an animated axis makes a new one each frame).
const MAX_INSTANCES: usize = 16_384;

/// The masks, kept across frames (`None`: a colour glyph, which vello_cpu draws).
pub(crate) struct GlyphMasks {
    masks: FastMap<MaskKey, Option<Arc<Mask>>>,
    /// Variable-font instances by their normalized coordinates, numbered from 1.
    coords: FastMap<Vec<i16>, u32>,
    resources: Resources,
    pixels: Vec<u8>,
}

impl Default for GlyphMasks {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphMasks {
    pub(crate) fn new() -> Self {
        Self {
            masks: FastMap::default(),
            coords: FastMap::default(),
            resources: Resources::new(),
            pixels: Vec::new(),
        }
    }

    /// The number mask keys give the variable-font instance at `coords` (0: none).
    fn coords_id(&mut self, coords: &[i16]) -> u32 {
        if coords.is_empty() {
            return 0;
        }
        if let Some(&id) = self.coords.get(coords) {
            return id;
        }
        // Called once per run, so no run is left holding a number given out again; the masks
        // go too, as they are keyed by the old numbers.
        if self.coords.len() >= MAX_INSTANCES {
            self.coords.clear();
            self.masks.clear();
        }
        let id = self.coords.len() as u32 + 1;
        self.coords.insert(coords.to_vec(), id);
        id
    }

    #[allow(clippy::too_many_arguments)]
    fn mask(
        &mut self,
        font: &FontData,
        size: f32,
        scale: f64,
        coords: &[i16],
        coords_id: u32,
        glyph: u32,
        quarter: u8,
    ) -> Option<Arc<Mask>> {
        let key = MaskKey {
            font: font.data.id(),
            index: font.index,
            size: size.to_bits(),
            scale: scale.to_bits(),
            coords: coords_id,
            glyph,
            quarter,
        };
        if let Some(mask) = self.masks.get(&key) {
            return mask.clone();
        }
        let mask = self
            .rasterize(font, size, scale, coords, glyph, quarter)
            .map(Arc::new);
        // A cache of a few thousand glyphs at a few sizes: start over past that.
        if self.masks.len() > 16_384 {
            self.masks.clear();
        }
        self.masks.insert(key, mask.clone());
        mask
    }

    fn rasterize(
        &mut self,
        font: &FontData,
        size: f32,
        scale: f64,
        coords: &[i16],
        glyph: u32,
        quarter: u8,
    ) -> Option<Mask> {
        let pixels = f64::from(size.abs()) * scale;
        if !pixels.is_finite() || pixels > 256.0 {
            return None;
        }
        let pad = (pixels * 1.5).ceil() + 8.0;
        let (width, height) = (
            (pixels * 4.0).ceil() + 2.0 * pad,
            (pixels * 3.0).ceil() + 2.0 * pad,
        );
        let (width, height) = (width as u16, height as u16);
        let origin = (pad + f64::from(quarter) * 0.25, (pixels * 2.0).ceil() + pad);
        let settings = vello_cpu::RenderSettings {
            num_threads: 0,
            ..Default::default()
        };
        let mut context = RenderContext::new_with(width, height, settings);
        context.set_transform(Affine::translate(origin) * Affine::scale(scale));
        context.set_paint(Color::WHITE);
        // A glyph that fails to render is skipped; the rest of the run still draws.
        let _ = context
            .glyph_run(&mut self.resources, font)
            .font_size(size)
            .normalized_coords(coords)
            .fill_glyphs(std::iter::once(vello_cpu::Glyph {
                id: glyph,
                x: 0.0,
                y: 0.0,
            }));
        context.flush();
        let (w, h) = (usize::from(width), usize::from(height));
        self.pixels.clear();
        self.pixels.resize(w * h * 4, 0);
        let pixmap = vello_cpu::PixmapMut::new(width, height, &mut self.pixels)?;
        context.render(pixmap, &mut self.resources);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for (index, pixel) in self.pixels.as_chunks::<4>().0.iter().enumerate() {
            let [r, g, b, a] = *pixel;
            if a == 0 {
                continue;
            }
            // White paint gives grey premultiplied pixels: anything else has its own colours.
            if r.abs_diff(a) > 1 || g.abs_diff(a) > 1 || b.abs_diff(a) > 1 {
                return None;
            }
            let (x, y) = (index % w, index / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
        if x0 >= x1 {
            return Some(Mask {
                left: 0,
                top: 0,
                width: 0,
                height: 0,
                coverage: Vec::new(),
            });
        }
        // A glyph reaching the canvas edge may be cut: vello_cpu draws it.
        if x0 == 0 || y0 == 0 || x1 == w || y1 == h {
            return None;
        }
        let mut coverage = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            coverage.extend((x0..x1).map(|x| self.pixels[(y * w + x) * 4 + 3]));
        }
        Some(Mask {
            left: x0 as i32 - pad as i32,
            top: y0 as i32 - origin.1 as i32,
            width: x1 - x0,
            height: y1 - y0,
            coverage,
        })
    }
}

/// A glyph placed in the frame: its mask and the device pixel of its origin.
struct Placed {
    mask: Arc<Mask>,
    x: i32,
    y: i32,
}

/// A run to blend in: its ink (inside its clip), its colour, the device pixels its clips leave
/// and its glyphs.
type PlacedRun = (Rect, [u8; 4], Rect, Vec<Placed>);

/// Glyph runs taken out of a replay, in paint order, to blend in after it.
pub(crate) struct GlyphBlits {
    skip: Vec<bool>,
    runs: Vec<([u8; 4], Rect, Vec<Placed>)>,
}

impl GlyphBlits {
    /// Ops the replay leaves out (indexed like the list's ops).
    pub(crate) fn skip(&self) -> &[bool] {
        &self.skip
    }

    /// Blends the runs into `pixels`, premultiplied RGBA covering `area` of the frame.
    pub(crate) fn blend(&self, pixels: &mut [u8], area: Rect) {
        let (ax, ay) = (area.x0 as i32, area.y0 as i32);
        let (width, height) = ((area.x1 - area.x0) as i32, (area.y1 - area.y0) as i32);
        for (color, clip, glyphs) in &self.runs {
            let [r, g, b, a] = color.map(u32::from);
            // Whole pixels (`pixel_clip`), here relative to `area`.
            let to = |value: f64, origin: i32, size: i32| {
                (value - f64::from(origin)).clamp(0.0, f64::from(size)) as i32
            };
            let (cx0, cx1) = (to(clip.x0, ax, width), to(clip.x1, ax, width));
            let (cy0, cy1) = (to(clip.y0, ay, height), to(clip.y1, ay, height));
            for placed in glyphs {
                let mask = &placed.mask;
                let (gx, gy) = (placed.x + mask.left - ax, placed.y + mask.top - ay);
                let (x0, x1) = (gx.max(cx0), (gx + mask.width as i32).min(cx1));
                let (y0, y1) = (gy.max(cy0), (gy + mask.height as i32).min(cy1));
                for y in y0..y1 {
                    let row = (y - gy) as usize * mask.width;
                    for x in x0..x1 {
                        let cover = u32::from(mask.coverage[row + (x - gx) as usize]);
                        if cover == 0 {
                            continue;
                        }
                        let alpha = (cover * a + 127) / 255;
                        let index = (y as usize * width as usize + x as usize) * 4;
                        let pixel = &mut pixels[index..index + 4];
                        let inverse = 255 - alpha;
                        for (channel, source) in pixel[..3].iter_mut().zip([r, g, b]) {
                            *channel = ((source * alpha + u32::from(*channel) * inverse + 127)
                                / 255) as u8;
                        }
                        pixel[3] =
                            (alpha + (u32::from(pixel[3]) * inverse + 127) / 255).min(255) as u8;
                    }
                }
            }
        }
    }
}

/// A uniform grid of the boxes drawn after an op, to find what overlaps or holds it.
pub(super) struct Grid {
    origin: (f64, f64),
    columns: usize,
    rows: usize,
    cells: Vec<Vec<Rect>>,
}

pub(super) const CELL: f64 = 32.0;

impl Grid {
    pub(super) fn new(area: Rect) -> Self {
        let columns = ((area.width() / CELL).ceil() as usize).max(1);
        let rows = ((area.height() / CELL).ceil() as usize).max(1);
        Self {
            origin: (area.x0, area.y0),
            columns,
            rows,
            cells: vec![Vec::new(); columns * rows],
        }
    }

    fn span(&self, rect: Rect) -> Option<(usize, usize, usize, usize)> {
        let to = |value: f64, origin: f64, count: usize| {
            (((value - origin) / CELL).floor()).clamp(0.0, count as f64 - 1.0) as usize
        };
        if rect.x1 <= rect.x0 || rect.y1 <= rect.y0 {
            return None;
        }
        Some((
            to(rect.x0, self.origin.0, self.columns),
            to(rect.y0, self.origin.1, self.rows),
            to(rect.x1, self.origin.0, self.columns),
            to(rect.y1, self.origin.1, self.rows),
        ))
    }

    pub(super) fn insert(&mut self, rect: Rect) {
        if let Some((x0, y0, x1, y1)) = self.span(rect) {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    self.cells[y * self.columns + x].push(rect);
                }
            }
        }
    }

    fn overlaps(&self, rect: Rect) -> bool {
        let Some((x0, y0, x1, y1)) = self.span(rect) else {
            return false;
        };
        (y0..=y1).any(|y| {
            (x0..=x1).any(|x| {
                self.cells[y * self.columns + x]
                    .iter()
                    .any(|other| other.intersect(rect).area() > 0.0)
            })
        })
    }

    /// Whether one box holds all of `rect`: it holds its corner, so it is in that cell.
    pub(super) fn covers(&self, rect: Rect) -> bool {
        let Some((x, y, _, _)) = self.span(rect) else {
            return false;
        };
        self.cells[y * self.columns + x].iter().any(|other| {
            other.x0 <= rect.x0 && other.y0 <= rect.y0 && other.x1 >= rect.x1 && other.y1 >= rect.y1
        })
    }
}

impl DisplayList {
    /// The glyph runs reaching `region` that can be blended in after the replay, decided as a
    /// redraw of the whole `frame` decides them: by what is drawn over their ink anywhere in
    /// the frame. Regions are drawn one at a time and may overlap; a run decided by what one
    /// region holds could be blended in one and rasterized in the next.
    pub(crate) fn plan_glyph_blits(
        &self,
        region: Rect,
        frame: Rect,
        masks: &mut GlyphMasks,
    ) -> GlyphBlits {
        let mut skip = vec![false; self.ops.len()];
        let mut placed: Vec<Option<PlacedRun>> = Vec::new();
        placed.resize_with(self.ops.len(), || None);
        // Under whole-pixel rectangle clips only: every pixel there is wholly in or out, so
        // blending a mask inside one leaves what rasterizing the run under it would.
        let mut clip_of: Vec<Option<Rect>> = vec![None; self.ops.len()];
        let mut inked: Option<Rect> = None;
        let mut clips = PixelClips::default();
        for (index, recorded) in self.ops.iter().enumerate() {
            if !clips.step(&recorded.op)
                && matches!(recorded.op, DisplayItem::Glyphs { .. })
                && recorded.bounds.intersect(frame).area() > 0.0
                && let Some(clip) = clips.current()
            {
                clip_of[index] = Some(clip);
                if recorded.bounds.intersect(region).area() > 0.0
                    && let Some(run) = self.place_run(index, clip, frame, masks)
                {
                    if run.0.width() > 0.0 && run.0.height() > 0.0 {
                        inked = Some(inked.map_or(run.0, |inked| inked.union(run.0)));
                    }
                    placed[index] = Some(run);
                }
            }
        }
        let Some(inked) = inked else {
            return GlyphBlits {
                skip,
                runs: Vec::new(),
            };
        };
        // From the last op back: a run is blended in only when nothing drawn after it overlaps
        // its ink. A later run counts by its ink however it is drawn, so a run is decided by
        // the ops over it alone, the same in every region and in the whole frame; grown by a
        // pixel, as vello_cpu draws it up to 1/8 px off its mask's quarter-pixel position.
        let mut later = Grid::new(inked);
        for index in (0..self.ops.len()).rev() {
            let recorded = &self.ops[index];
            let cover = if let Some(ink) = placed[index].as_ref().map(|run| run.0) {
                if later.overlaps(ink) {
                    placed[index] = None;
                } else {
                    skip[index] = true;
                }
                ink.inflate(1.0, 1.0)
            } else {
                if matches!(recorded.op, DisplayItem::PushClip { .. } | DisplayItem::Pop)
                    || recorded.bounds.intersect(inked).area() <= 0.0
                {
                    continue;
                }
                clip_of[index]
                    .and_then(|clip| self.place_run(index, clip, frame, masks))
                    .map_or(recorded.bounds, |run| run.0.inflate(1.0, 1.0))
            };
            let cover = cover.intersect(inked);
            if cover.area() > 0.0 {
                later.insert(cover);
            }
        }
        let runs = placed
            .into_iter()
            .flatten()
            .map(|(_, color, clip, run)| (color, clip, run))
            .collect();
        GlyphBlits { skip, runs }
    }

    /// The glyph run at `index` placed from its masks, its ink cut to `clip` and the frame;
    /// None when it cannot be (a rotated run, a colour glyph).
    fn place_run(
        &self,
        index: usize,
        clip: Rect,
        frame: Rect,
        masks: &mut GlyphMasks,
    ) -> Option<PlacedRun> {
        let DisplayItem::Glyphs {
            font,
            size,
            coords,
            transform,
            color,
            glyphs,
        } = &self.ops[index].op
        else {
            return None;
        };
        let [a, b, c, d, e, f] = transform.as_coeffs();
        if b != 0.0 || c != 0.0 || a != d || a <= 0.0 {
            return None;
        }
        let mut run = Vec::with_capacity(glyphs.len());
        let mut ink = Rect::new(f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        let coords_id = masks.coords_id(coords);
        for glyph in glyphs.iter() {
            let x = e + a * f64::from(glyph.x);
            let y = (d * f64::from(glyph.y) + f).round();
            let mut whole = x.floor();
            let mut quarter = ((x - whole) * 4.0).round() as u8;
            if quarter == 4 {
                whole += 1.0;
                quarter = 0;
            }
            let mask = masks.mask(font, *size, a, coords, coords_id, glyph.id, quarter)?;
            let (x, y) = (whole as i32, y as i32);
            if mask.width > 0 {
                ink = ink.union(Rect::new(
                    f64::from(x + mask.left),
                    f64::from(y + mask.top),
                    f64::from(x + mask.left + mask.width as i32),
                    f64::from(y + mask.top + mask.height as i32),
                ));
            }
            run.push(Placed { mask, x, y });
        }
        let rgba = color.to_rgba8().to_u8_array();
        Some((ink.intersect(clip).intersect(frame), rgba, clip, run))
    }
}

/// Damage reaching a glyph run takes in the whole run. Whether a run is blended from cached
/// masks or rasterized depends on what is drawn over it (`plan_glyph_blits`), and the two
/// differ by a few levels: a change touching part of a run can switch it, and all of it must
/// then be drawn the new way, or its untouched part keeps the old pixels.
pub(super) fn grow_to_glyph_runs(list: &DisplayList, rects: &mut Vec<Rect>) {
    let touched = rects.clone();
    let Some(reach) = touched.iter().copied().reduce(|all, rect| all.union(rect)) else {
        return;
    };
    for op in &list.ops {
        if matches!(op.op, DisplayItem::Glyphs { .. })
            && reach.intersect(op.bounds).area() > 0.0
            && touched
                .iter()
                .any(|rect| rect.intersect(op.bounds).area() > 0.0)
        {
            rects.push(op.bounds);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::PaintGlyph;

    const LIGHT: [i16; 2] = [-16384; 2];
    const BOLD: [i16; 2] = [16384; 2];

    fn inter() -> (FontData, Vec<PaintGlyph>) {
        let bytes = include_bytes!("../../../packages/headless/fonts/InterVariable.ttf").to_vec();
        let charmap = swash::FontRef::from_index(&bytes, 0)
            .expect("font")
            .charmap();
        let glyphs = "Wave"
            .chars()
            .enumerate()
            .map(|(index, c)| PaintGlyph {
                id: u32::from(charmap.map(c)),
                x: 4.0 + 16.0 * index as f32,
                y: 30.0,
            })
            .collect();
        let font = FontData::new(vello::peniko::Blob::new(Arc::new(bytes)), 0);
        (font, glyphs)
    }

    /// The pixels blended in for the run at the variable-font instance `coords`.
    fn blended(
        masks: &mut GlyphMasks,
        font: &FontData,
        glyphs: &[PaintGlyph],
        coords: &[i16],
    ) -> Vec<u8> {
        let list = DisplayList {
            ops: vec![Arc::new(Recorded {
                op: DisplayItem::Glyphs {
                    font: std::borrow::Cow::Owned(font.clone()),
                    size: 20.0,
                    coords: std::borrow::Cow::Owned(coords.to_vec()),
                    transform: Affine::IDENTITY,
                    color: Color::BLACK,
                    glyphs: std::borrow::Cow::Owned(glyphs.to_vec()),
                },
                hash: 0,
                content: 0,
                bounds: EVERYWHERE,
            })],
            ..Default::default()
        };
        let region = Rect::new(0.0, 0.0, 80.0, 48.0);
        let blits = list.plan_glyph_blits(region, region, masks);
        assert!(blits.skip()[0], "the run is blended from masks");
        let mut pixels = vec![0_u8; 80 * 48 * 4];
        blits.blend(&mut pixels, region);
        pixels
    }

    #[test]
    fn two_variable_font_instances_blend_their_own_masks() {
        let (font, glyphs) = inter();
        let mut shared = GlyphMasks::new();
        let light = blended(&mut shared, &font, &glyphs, &LIGHT);
        let bold = blended(&mut shared, &font, &glyphs, &BOLD);
        assert!(light != bold, "the instances differ");
        assert!(
            bold == blended(&mut GlyphMasks::new(), &font, &glyphs, &BOLD),
            "the second instance draws as it does alone"
        );
        assert!(
            light == blended(&mut shared, &font, &glyphs, &LIGHT),
            "the first instance still draws as it did"
        );
    }

    #[test]
    fn instances_numbered_again_past_the_limit_draw_their_own_masks() {
        let (font, glyphs) = inter();
        let mut shared = GlyphMasks::new();
        blended(&mut shared, &font, &glyphs, &LIGHT);
        let other = |index: usize| [index as u16 as i16, 1];
        for index in 1..MAX_INSTANCES {
            shared.coords_id(&other(index));
        }
        assert!(
            blended(&mut shared, &font, &glyphs, &BOLD)
                == blended(&mut GlyphMasks::new(), &font, &glyphs, &BOLD),
            "an instance numbered after the others are let go draws as it does alone"
        );
        for index in 0..3 * MAX_INSTANCES {
            shared.coords_id(&other(index));
            assert!(
                shared.coords.len() <= MAX_INSTANCES,
                "the instances are bounded"
            );
        }
    }
}
