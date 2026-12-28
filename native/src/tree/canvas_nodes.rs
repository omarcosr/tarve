//! `<canvas>` nodes: each holds a bitmap (`crate::canvas::Bitmap`) that the lists from its
//! `canvas` prop and from `app.canvas(id)` (`Tree::set_canvas`) draw on, once each, in the order
//! they come. The images they draw are loaded into the image cache as image nodes' are; another
//! canvas they draw is its bitmap as it is then; an `OffscreenCanvas` or an `ImageBitmap` is the
//! pixels it held, by handle (`super::offscreen`).
use std::collections::VecDeque;

use super::offscreen::BitmapImage;
use super::*;
#[cfg(feature = "rust-host")]
use crate::canvas::typed::CanvasDrawing;
use crate::canvas::{Bitmap, CanvasImage, CanvasList, Rasterizer, Shaper};
use crate::protocol::{CanvasImageSource, CanvasPayload};
use swash::scale::ScaleContext;

/// An image a list draws: as an image node carries it, a canvas by id, or pixels by handle.
#[derive(Clone)]
enum Source {
    Image(Node),
    Canvas(String),
    Bitmap(BitmapImage),
}

/// A list not drawn yet, and its images.
struct Pending {
    list: CanvasList,
    sources: Vec<Source>,
}

struct CanvasEntry {
    bitmap: Bitmap,
    /// Lists that came while an image of the first was still loading, oldest first: they are
    /// drawn in order once it is in (or failed).
    pending: VecDeque<Pending>,
    /// The images the last list drew: the image cache keeps them for the next.
    sources: Vec<Source>,
}

#[derive(Default)]
pub(super) struct Canvases {
    entries: HashMap<String, CanvasEntry>,
    raster: Rasterizer,
    /// Glyph outlines for stroked text, made on the first.
    outlines: Option<ScaleContext>,
    /// `scrollPathIntoView` boxes to show once laid out: the canvas, the box in bitmap pixels,
    /// the bitmap's size.
    reveals: Vec<(String, BoxRect, (u32, u32))>,
}

/// CSS `scrollIntoView`'s `nearest`: how far a viewport from `viewport_start` to `viewport_end`
/// scrolls to show the box from `start` to `end`.
fn nearest(start: f64, end: f64, viewport_start: f64, viewport_end: f64) -> f64 {
    let overflows = start < viewport_start && end > viewport_end;
    if overflows || (start >= viewport_start && end <= viewport_end) {
        0.0
    } else if (start < viewport_start) == (end - start < viewport_end - viewport_start) {
        start - viewport_start
    } else {
        end - viewport_end
    }
}

impl Canvases {
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.entries.remove(id);
    }

    /// The image cache keys the canvases draw, which pruning keeps.
    pub(super) fn image_keys(&self) -> impl Iterator<Item = &str> {
        let mut keys = Vec::new();
        for entry in self.entries.values() {
            let pending = entry.pending.iter().flat_map(|pending| &pending.sources);
            for source in entry.sources.iter().chain(pending) {
                source_keys(source, &mut keys);
            }
        }
        keys.into_iter()
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.entries.retain(|id, _| keep(id));
    }
}

/// A payload's list, checked, and the images it draws.
fn list_of(payload: &CanvasPayload) -> Result<(CanvasList, Vec<Source>), String> {
    let bytes = payload
        .list
        .bytes()
        .map_err(|error| format!("invalid base64 canvas list: {error}"))?;
    let list = CanvasList::new(Arc::from(bytes))?;
    if list.image_count > payload.images.len() {
        return Err("its list draws an image it does not name".into());
    }
    let sources = payload
        .images
        .iter()
        .map(source)
        .collect::<Result<_, _>>()?;
    Ok((list, sources))
}

/// What a list draws for an image source.
fn source(image: &CanvasImageSource) -> Result<Source, String> {
    let image_node = |set: &dyn Fn(&mut Node)| {
        let mut node = Node::blank(
            String::new(),
            "image",
            crate::protocol::NodeStyle::default(),
        );
        set(&mut node);
        Source::Image(node)
    };
    Ok(match image {
        CanvasImageSource::Path { path } => {
            image_node(&|node| node.extra_mut().src.clone_from(path))
        }
        CanvasImageSource::Image { image } => {
            image_node(&|node| node.extra_mut().image = Some(image.clone()))
        }
        CanvasImageSource::Canvas { canvas } => Source::Canvas(canvas.clone()),
        // Its pixels as the store holds them now: the handle may go once the command is read.
        CanvasImageSource::Bitmap { bitmap } => Source::Bitmap(bitmap.resolved()?),
    })
}

/// The image cache keys `source` draws.
fn source_keys<'a>(source: &'a Source, keys: &mut Vec<&'a str>) {
    if let Source::Image(node) = source {
        keys.extend(image_cache_key(node));
    }
}

impl Tree {
    /// A canvas node arrived, or its `canvas` prop changed: its bitmap draws that list.
    pub(super) fn sync_canvas_node(&mut self, node: &Node) {
        let Some(payload) = node.extra().canvas.as_deref() else {
            return;
        };
        if let Err(error) = self.add_canvas_list(&node.id, payload) {
            self.warnings.push(format!("Canvas '{}': {error}", node.id));
        }
    }

    /// `app.canvas(id)`: a list the canvas `id` draws on its bitmap.
    pub(crate) fn set_canvas(&mut self, id: &str, payload: &CanvasPayload) -> Result<(), String> {
        match self.entries.get(id) {
            Some(entry) if entry.node.kind == NodeKind::Canvas => {}
            _ => return Err(format!("No <canvas> with id '{id}'")),
        }
        self.add_canvas_list(id, payload)
    }

    /// A Rust app's `app.canvas(id)`: a drawing the canvas `id` draws on its bitmap, as a list.
    #[cfg(feature = "rust-host")]
    pub(crate) fn set_canvas_drawing(
        &mut self,
        id: &str,
        drawing: CanvasDrawing,
    ) -> Result<(), String> {
        match self.entries.get(id) {
            Some(entry) if entry.node.kind == NodeKind::Canvas => {}
            _ => return Err(format!("No <canvas> with id '{id}'")),
        }
        let (list, images) = CanvasList::typed(drawing)?;
        if list.image_count > images.len() {
            return Err("its drawing draws an image it does not name".into());
        }
        let sources = images.iter().map(source).collect::<Result<_, _>>()?;
        self.add_list(id, list, sources);
        Ok(())
    }

    fn add_canvas_list(&mut self, id: &str, payload: &CanvasPayload) -> Result<(), String> {
        let (list, sources) = list_of(payload)?;
        self.add_list(id, list, sources);
        Ok(())
    }

    fn add_list(&mut self, id: &str, list: CanvasList, sources: Vec<Source>) {
        if let Some(rect) = list.reveal {
            self.canvases
                .reveals
                .push((id.to_string(), rect, (list.width, list.height)));
            // A frame runs `compute`, which shows it.
            self.dirty.paint = true;
        }
        self.prepare_canvas_images(id, &sources);
        let entry = self
            .canvases
            .entries
            .entry(id.to_string())
            .or_insert_with(|| CanvasEntry {
                bitmap: Bitmap::new(list.width, list.height),
                pending: VecDeque::new(),
                sources: Vec::new(),
            });
        // A list that clears the bitmap or sizes it anew leaves nothing of what the lists
        // waiting before it would draw: they go, and it waits on its own images alone.
        let size = entry.pending.back().map_or_else(
            || entry.bitmap.size(),
            |last| (last.list.width, last.list.height),
        );
        if list.clears || size != (list.width, list.height) {
            entry.pending.clear();
        }
        entry.pending.push_back(Pending { list, sources });
        self.draw_canvas_lists(id);
    }

    /// Puts the images a canvas draws into the cache.
    fn prepare_canvas_images(&mut self, id: &str, sources: &[Source]) {
        for source in sources {
            if let Source::Image(node) = source {
                self.prepare_canvas_image(id, node);
            }
        }
    }

    /// Puts what an image a canvas draws gives into the cache, as for an image node.
    fn prepare_canvas_image(&mut self, id: &str, node: &Node) {
        let Some(key) = image_cache_key(node) else {
            return;
        };
        // An image node's texture holds it alone: the canvas draws its pixels.
        if self.released_images.contains(key) {
            self.restore_image_pixels(&[key.to_string()]);
        }
        if self.images.contains_key(key)
            || self.failed_images.contains(key)
            || is_remote_image(node)
        {
            return;
        }
        match prepare_image(node) {
            Ok(prepared) => self.store_prepared(id, key.to_string(), prepared),
            Err(error) => {
                self.failed_images.insert(key.to_string());
                self.warnings
                    .push(format!("Canvas '{id}': image '{key}': {error}"));
            }
        }
    }

    /// The pixels of an image a canvas draws: `Ok(None)` when it will have none (it failed),
    /// `Err` while it still loads. A local image decodes now, at its natural size; a remote one
    /// is asked for after the next paint, as for an image node.
    fn canvas_image(&mut self, node: &Node) -> Result<Option<CanvasImage>, ()> {
        let Some(key) = image_cache_key(node) else {
            return Ok(None);
        };
        if self.images.get(key).is_none() {
            // Drawn from its own pixels: a box of no size (its size unknown yet) bounds no side.
            let (width, height) = self.images.natural(key).unwrap_or((0, 0));
            self.painted_without_pixels(node, key, (f64::from(width), f64::from(height)));
        }
        let (Some(image), Some((width, height))) = (self.images.get(key), self.images.natural(key))
        else {
            let failed = self.failed_images.contains(key)
                || self.remote_images.get(key) == Some(&RemoteImageState::Failed)
                || !is_remote_image(node);
            return if failed { Ok(None) } else { Err(()) };
        };
        Ok(Some(CanvasImage {
            key: key.to_string(),
            image: image.clone(),
            natural: (f64::from(width), f64::from(height)),
        }))
    }

    /// What a list draws for `source`: `Ok(None)` nothing, `Err` while an image it needs loads.
    fn canvas_source(&mut self, source: &Source) -> Result<Option<CanvasImage>, ()> {
        match source {
            Source::Image(node) => self.canvas_image(node),
            Source::Canvas(canvas) => Ok(self.canvases.entries.get_mut(canvas).and_then(|other| {
                let (width, height) = other.bitmap.size();
                Some(CanvasImage {
                    key: format!("canvas:{canvas}"),
                    image: other.bitmap.picture()?.clone(),
                    natural: (f64::from(width), f64::from(height)),
                })
            })),
            // Its handle was held when the list came (`source`).
            Source::Bitmap(bitmap) => Ok(bitmap.image().ok().flatten()),
        }
    }

    /// An image lists may wait for will have no pixels (its fetch failed): the canvases'
    /// waiting lists draw now, as no repaint is due to draw them.
    pub(super) fn draw_waiting_canvases(&mut self) {
        let waiting: Vec<String> = self
            .canvases
            .entries
            .iter()
            .filter(|(_, entry)| !entry.pending.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        for id in waiting {
            self.draw_canvas_lists(&id);
        }
    }

    /// Draws the canvas `id`'s pending lists on its bitmap, oldest first, up to one whose
    /// images are still loading.
    fn draw_canvas_lists(&mut self, id: &str) {
        loop {
            let Some(sources) = self
                .canvases
                .entries
                .get(id)
                .and_then(|entry| entry.pending.front())
                .map(|pending| pending.sources.clone())
            else {
                return;
            };
            let mut images = Vec::with_capacity(sources.len());
            for source in &sources {
                match self.canvas_source(source) {
                    Ok(image) => images.push(image),
                    Err(()) => return,
                }
            }
            let Canvases {
                entries,
                raster,
                outlines,
                ..
            } = &mut self.canvases;
            let Some(entry) = entries.get_mut(id) else {
                return;
            };
            let Some(Pending { list, sources }) = entry.pending.pop_front() else {
                return;
            };
            // A new width or height: as in HTML, the bitmap starts over, transparent.
            if entry.bitmap.size() != (list.width, list.height) {
                entry.bitmap = Bitmap::new(list.width, list.height);
            }
            let outlines = outlines.get_or_insert_with(ScaleContext::new);
            let (fonts, layouts) = self.text.shaping();
            let mut shaper = Shaper {
                fonts,
                layouts,
                outlines,
            };
            let drawn = entry.bitmap.draw(&list, &images, raster, &mut shaper);
            entry.sources = sources;
            if let Err(error) = drawn {
                self.warnings.push(format!("Canvas '{id}': {error}"));
            }
            self.dirty.paint = true;
            self.mark_paint_changed(id);
        }
    }

    /// `scrollPathIntoView`: the scroll areas around each canvas scroll to show the box it asked
    /// for, as `scrollIntoView` shows an element there: its top at the top of each (block
    /// `start`), moved sideways only as far as it takes (inline `nearest`).
    pub(super) fn reveal_canvas_boxes(&mut self) {
        for (id, rect, (width, height)) in std::mem::take(&mut self.canvases.reveals) {
            // Not on screen (another page, a collapsed panel): nowhere to scroll.
            let (Some(entry), Some(shown)) = (self.entries.get(&id), self.visible_rect(&id)) else {
                continue;
            };
            if width == 0 || height == 0 {
                continue;
            }
            // The bitmap fills the content box (`paint_canvas`).
            let pad = entry.node.insets(StyleKey::Padding);
            let border = entry.node.insets(StyleKey::BorderWidth);
            let x0 = shown.x0 + f64::from(pad[3] + border[3]);
            let y0 = shown.y0 + f64::from(pad[0] + border[0]);
            let scale_x = (shown.x1 - f64::from(pad[1] + border[1]) - x0) / f64::from(width);
            let scale_y = (shown.y1 - f64::from(pad[2] + border[2]) - y0) / f64::from(height);
            let mut target = BoxRect::new(
                x0 + rect.x0 * scale_x,
                y0 + rect.y0 * scale_y,
                x0 + rect.x1 * scale_x,
                y0 + rect.y1 * scale_y,
            );
            let mut parent = entry.parent;
            while let Some(parent_key) = parent {
                let entry = &self.entries[parent_key];
                parent = entry.parent;
                if entry.node.kind != "scroll" {
                    continue;
                }
                let scroll_id = entry.node.id.clone();
                let (old_x, old_y) = (entry.scroll_x, entry.scroll);
                let (can_x, can_y) = (entry.scroll_max_x > 0.0, entry.scroll_max > 0.0);
                let Some(viewport) = self.visible_rect(&scroll_id) else {
                    continue;
                };
                let dx = if can_x {
                    nearest(target.x0, target.x1, viewport.x0, viewport.x1)
                } else {
                    0.0
                };
                let dy = if can_y { target.y0 - viewport.y0 } else { 0.0 };
                let mut events = self.scroll_to_2d(&scroll_id, old_x + dx, old_y + dy);
                for event in &mut events {
                    event.set_scroll_source("program");
                }
                self.pending_layout_events.extend(events);
                let scrolled = &self.entries[&scroll_id];
                target = target + Vec2::new(old_x - scrolled.scroll_x, old_y - scrolled.scroll);
            }
        }
    }

    /// Shows the canvas `id`'s bitmap over its content box (`rect` less padding and border),
    /// scaled to it as a browser does.
    pub(super) fn paint_canvas<P: PaintTarget>(
        &mut self,
        node: &Node,
        rect: BoxRect,
        transform: Affine,
        target: &mut P,
    ) {
        self.draw_canvas_lists(&node.id);
        let Some(entry) = self.canvases.entries.get_mut(&node.id) else {
            return;
        };
        let (width, height) = entry.bitmap.size();
        let (Some(frame), Some(pixmap)) = (entry.bitmap.frame(), entry.bitmap.pixmap().cloned())
        else {
            return;
        };
        let pad = node.insets(StyleKey::Padding);
        let border = node.insets(StyleKey::BorderWidth);
        let x0 = rect.x0 + f64::from(pad[3] + border[3]);
        let y0 = rect.y0 + f64::from(pad[0] + border[0]);
        let x1 = rect.x1 - f64::from(pad[1] + border[1]);
        let y1 = rect.y1 - f64::from(pad[2] + border[2]);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        target.draw_bitmap(
            &node.id,
            &frame,
            &pixmap,
            transform
                * Affine::translate((x0, y0))
                * Affine::scale_non_uniform(
                    (x1 - x0) / f64::from(width),
                    (y1 - y0) / f64::from(height),
                ),
        );
    }

    /// `getImageData`: the canvas `id`'s pixels in the rect, straight-alpha RGBA rows, after
    /// the lists it has (one waiting for an image draws once it is in).
    pub(crate) fn read_canvas(
        &mut self,
        id: &str,
        x: i64,
        y: i64,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, String> {
        self.draw_canvas_lists(id);
        let entry = self
            .canvases
            .entries
            .get(id)
            .ok_or_else(|| format!("No <canvas> with id '{id}'"))?;
        entry.bitmap.read(x, y, width, height)
    }

    /// A Rust app's snapshot of the `<canvas>` `id` (its lists so far drawn first) into the
    /// reserved image `image` (`offscreen::reserve`): `createPattern` of it, an `OffscreenCanvas`
    /// drawing it. Without such a canvas the image is transparent, of no size.
    #[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
    pub(crate) fn snapshot_canvas(&mut self, id: &str, image: u32) -> Result<(), String> {
        self.draw_canvas_lists(id);
        let Some(entry) = self.canvases.entries.get_mut(id) else {
            super::offscreen::fill(image, None, 0, 0);
            return Err(format!("No <canvas> with id '{id}'"));
        };
        let (width, height) = entry.bitmap.size();
        super::offscreen::fill(image, entry.bitmap.picture().cloned(), width, height);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn canvas_size(&self, id: &str) -> Option<(u32, u32)> {
        self.canvases
            .entries
            .get(id)
            .map(|entry| entry.bitmap.size())
    }
}
