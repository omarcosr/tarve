//! Ops painted over: a draw whose every pixel a later opaque box repaints is left out of the
//! replay. vello_cpu drops what an opaque fill covers only per whole tile and outside layers,
//! and flattens and strips the covered path first.
use super::glyph_blit::{CELL, Grid};
use super::*;

/// The opaque boxes painted after an op, to find one that holds it. A box spanning many grid
/// cells (a background holds most of what is under it) goes in a short list instead: put in
/// every cell, it would cost more than the ops it can leave out. The grid is made on first use.
struct Covers {
    region: Rect,
    large: Vec<Rect>,
    grid: Option<Grid>,
}

/// Cells from which a box is large, and how many large ones are kept (each op checks them all).
const LARGE_CELLS: f64 = 64.0;
const LARGE_KEPT: usize = 16;

fn holds(outer: Rect, inner: Rect) -> bool {
    outer.x0 <= inner.x0 && outer.y0 <= inner.y0 && outer.x1 >= inner.x1 && outer.y1 >= inner.y1
}

impl Covers {
    fn insert(&mut self, cover: Rect) {
        if (cover.width() / CELL).ceil() * (cover.height() / CELL).ceil() <= LARGE_CELLS {
            let region = self.region;
            self.grid
                .get_or_insert_with(|| Grid::new(region))
                .insert(cover);
            return;
        }
        if self.large.iter().any(|kept| holds(*kept, cover)) {
            return;
        }
        // Every op still to come lies before both: what a kept box holds, this one holds too.
        self.large.retain(|kept| !holds(cover, *kept));
        if self.large.len() < LARGE_KEPT {
            self.large.push(cover);
        }
    }

    fn hold(&self, pixels: Rect) -> bool {
        self.large.iter().any(|cover| holds(*cover, pixels))
            || self.grid.as_ref().is_some_and(|grid| grid.covers(pixels))
    }
}

/// The pixels a fill paints with full coverage and an opaque colour, when it is an
/// axis-aligned box (a rounded one: its box inset by its largest radius).
fn opaque_pixels(op: &DisplayItem<'_>) -> Option<Rect> {
    let DisplayItem::Fill {
        transform,
        paint: ItemPaint::Solid(color),
        path,
        ..
    } = op
    else {
        return None;
    };
    let [_, b, c, _, _, _] = transform.as_coeffs();
    if color.components[3] < 1.0 || b != 0.0 || c != 0.0 {
        return None;
    }
    let local = match path {
        ItemShape::Rect(rect) => rect.abs(),
        ItemShape::RoundedRect(rounded) => {
            let radii = rounded.radii();
            let radius = radii
                .top_left
                .max(radii.top_right)
                .max(radii.bottom_right)
                .max(radii.bottom_left);
            rounded.rect().abs().inflate(-radius, -radius)
        }
        _ => return None,
    };
    let device = transform.transform_rect_bbox(local);
    let pixels = Rect::new(
        device.x0.ceil(),
        device.y0.ceil(),
        device.x1.floor(),
        device.y1.floor(),
    );
    (local.width() > 0.0
        && local.height() > 0.0
        && pixels.width() > 0.0
        && pixels.height() > 0.0
        && pixels.area().is_finite())
    .then_some(pixels)
}

impl DisplayList {
    /// The ops of `range` (indexed like the list's ops) whose pixels in `region` (whole device
    /// pixels) an opaque box later in the range paints over, inside no layer but whole-pixel
    /// rectangle clips. None when no op is.
    pub(super) fn occluded(
        &self,
        region: Rect,
        range: std::ops::Range<usize>,
    ) -> Option<Vec<bool>> {
        let mut clips = PixelClips::default();
        let mut covers = Vec::new();
        for (index, recorded) in self.ops[..range.end].iter().enumerate() {
            if clips.step(&recorded.op) || index < range.start {
                continue;
            }
            if let Some(clip) = clips.current()
                && let Some(pixels) = opaque_pixels(&recorded.op)
            {
                let cover = pixels.intersect(clip).intersect(region);
                if cover.width() > 0.0 && cover.height() > 0.0 {
                    covers.push((index, cover));
                }
            }
        }
        if covers.is_empty() {
            return None;
        }
        let mut culled: Option<Vec<bool>> = None;
        let mut later = Covers {
            region,
            large: Vec::new(),
            grid: None,
        };
        for index in range.rev() {
            let recorded = &self.ops[index];
            let cover = covers
                .last()
                .filter(|(at, _)| *at == index)
                .map(|(_, cover)| *cover);
            if cover.is_some() {
                covers.pop();
            }
            if matches!(
                recorded.op,
                DisplayItem::Fill { .. }
                    | DisplayItem::Stroke { .. }
                    | DisplayItem::Shadow { .. }
                    | DisplayItem::Image { .. }
                    | DisplayItem::Glyphs { .. }
            ) {
                let bounds = recorded.bounds.intersect(region);
                let pixels = Rect::new(
                    bounds.x0.floor(),
                    bounds.y0.floor(),
                    bounds.x1.ceil(),
                    bounds.y1.ceil(),
                );
                if bounds.width() > 0.0 && bounds.height() > 0.0 && later.hold(pixels) {
                    // Not drawn: it covers nothing for the ops before it.
                    culled.get_or_insert_with(|| vec![false; self.ops.len()])[index] = true;
                    continue;
                }
            }
            if let Some(cover) = cover {
                later.insert(cover);
            }
        }
        culled
    }
}
