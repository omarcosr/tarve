//! Shell icon frames (`.exe`/`.dll`/`.lnk`) loaded at the size they are drawn.
use super::*;

/// How long an icon's drawn size holds before the frame of that size is asked for. While the
/// size moves (a transition, an ancestor's transform, a resize) the frame loaded nearest it is
/// drawn, so an animation does not ask for a frame per pixel it passes.
const SETTLE_MS: f64 = 100.0;

/// Frames no icon draws or waits for any more stay, the most recently left first, so an icon
/// shown again (a row scrolled back, a hover ending) draws its frame at once: this many a
/// source, within [`MAX_IDLE_FRAME_BYTES`] for all. The rest go with their natural image.
const MAX_IDLE_FRAMES: usize = 4;
const MAX_IDLE_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// A shell icon frame at `size` px: requested on the image workers (`image` is `None` until it
/// arrives, and stays so when it failed: another frame is drawn instead).
struct IconFrame {
    size: u32,
    /// The worker request, also the renderer's texture key.
    key: String,
    image: Option<ImageData>,
    /// When an icon last stopped drawing it or waiting for it (`IconFrames::left`).
    left: u64,
}

/// What an icon node drew in the last paint that reached it.
struct Drawn {
    src: String,
    /// The physical size it was drawn at, px; its natural frame's when not smaller.
    size: u32,
    /// Paint clock time from which that size counts as settled.
    settles_at: f64,
    /// The frame drawn: its size, 0 for the natural frame.
    frame: u32,
}

/// Shell icon frames by source, and what each icon node draws.
#[derive(Default)]
pub(super) struct IconFrames {
    frames: HashMap<String, Vec<IconFrame>>,
    drawn: HashMap<String, Drawn>,
    /// Nodes drawn with another frame while their size moved, and when it settles: they paint
    /// again then (`Tree::settle_icon_frames`) and ask for the frame of their size.
    settling: HashMap<String, f64>,
    /// Counts the times icons left a frame, ordering the idle ones.
    left: u64,
    /// A frame was asked for or left: idle frames may pass their bounds (`IconFrames::evict`).
    stale: bool,
    /// Set while painting apart from the window (an element dragged out to other apps): icons
    /// draw the smallest frame loaded at least their size, else the natural one, and leave
    /// what the window draws as it is.
    pub(super) apart: bool,
}

/// Renders a shell icon frame on an image worker (see `remote_image`).
pub(crate) fn decode_icon_frame(path: &str, size: u32) -> Result<DecodedImage, String> {
    let (width, height, rgba) = crate::exe_icon::load_sized(path, size)?;
    rgba_image_data(width, height, rgba, true).map(DecodedImage::full)
}

fn frame_bytes(frame: &IconFrame) -> usize {
    frame
        .image
        .as_ref()
        .map_or(0, |image| image.data.data().len())
}

/// An icon stopped drawing (or waiting for) the `size` frame in `list`.
fn leave(list: &mut [IconFrame], left: &mut u64, stale: &mut bool, size: u32) {
    if let Some(frame) = list.iter_mut().find(|frame| frame.size == size) {
        *left += 1;
        frame.left = *left;
        *stale = true;
    }
}

/// The smallest loaded frame in `list` of at least `size` px, sampled down rather than up: a
/// smaller one would draw softer than the natural frame.
fn covering(list: &[IconFrame], size: u32) -> Option<&IconFrame> {
    list.iter()
        .filter(|frame| frame.image.is_some() && frame.size >= size)
        .min_by_key(|frame| frame.size)
}

/// The loaded frame in `list` nearest `size` px, the larger of two as near (sampled down rather
/// than up), when nearer than the natural one (`natural` px, larger than any).
fn nearest(list: &[IconFrame], size: u32, natural: u32) -> Option<&IconFrame> {
    let distance = |frame: u32| {
        let ratio = f64::from(frame) / f64::from(size);
        ratio.max(1.0 / ratio)
    };
    list.iter()
        .filter(|frame| frame.image.is_some())
        .min_by(|a, b| {
            distance(a.size)
                .total_cmp(&distance(b.size))
                .then(b.size.cmp(&a.size))
        })
        .filter(|frame| distance(frame.size) < distance(natural))
}

/// `frame`, once loaded, drawn over the box the natural `image` covers at `fx`, `fy`.
fn frame_drawn<'a>(
    frame: &'a IconFrame,
    image: &ImageData,
    (fx, fy): (f64, f64),
) -> Option<(&'a str, &'a ImageData, f64, f64)> {
    let pixels = frame.image.as_ref()?;
    Some((
        frame.key.as_str(),
        pixels,
        fx * f64::from(image.width) / f64::from(pixels.width),
        fy * f64::from(image.height) / f64::from(pixels.height),
    ))
}

impl IconFrames {
    /// `drawn` (texture key, image, x and y scale) of image node `id` showing the shell icon
    /// `src` at `scale` device pixels per layout pixel (across, down), or the frame of the size
    /// it is drawn at when that is below the natural frame's. That frame is asked for once the
    /// size has held [`SETTLE_MS`] (at once on the node's first paint unless `moving`: it or
    /// what holds it animates); until it is loaded the frame loaded nearest the size is drawn.
    /// The layout keeps the natural size.
    pub(super) fn sized<'a>(
        &'a mut self,
        requests: &mut Vec<String>,
        (id, src, now): (&str, &str, f64),
        (sx, sy): (f64, f64),
        moving: impl FnOnce() -> bool,
        drawn: (&'a str, &'a ImageData, f64, f64),
    ) -> (&'a str, &'a ImageData, f64, f64) {
        let (_, image, fx, fy) = drawn;
        let natural = image.width.max(image.height);
        let wanted = crate::exe_icon::frame_size(
            (f64::from(image.width) * fx * sx).max(f64::from(image.height) * fy * sy),
            natural,
        );
        // At rest on the frame of its size, as nearly every paint finds an icon. A node's
        // `frame` is always loaded: eviction and pruning keep it while the node draws it.
        if let Some(size) = wanted
            && self
                .drawn
                .get(id)
                .is_some_and(|node| node.size == size && node.frame == size && node.src == src)
        {
            return self
                .frames
                .get(src)
                .and_then(|list| list.iter().find(|frame| frame.size == size))
                .and_then(|frame| frame_drawn(frame, image, (fx, fy)))
                .unwrap_or(drawn);
        }
        if self.apart {
            return wanted
                .and_then(|size| covering(self.frames.get(src)?, size))
                .and_then(|frame| frame_drawn(frame, image, (fx, fy)))
                .unwrap_or(drawn);
        }
        let size = wanted.unwrap_or(natural);
        let Self {
            frames,
            drawn: nodes,
            settling,
            left,
            stale,
            ..
        } = self;
        let node = match nodes.get_mut(id) {
            Some(node) if node.src == src => node,
            _ => {
                // Shown for the first time (or another icon): at rest unless it animates.
                let first = Drawn {
                    src: src.to_string(),
                    size,
                    settles_at: if moving() {
                        now + SETTLE_MS
                    } else {
                        f64::NEG_INFINITY
                    },
                    frame: 0,
                };
                if let Some(gone) = nodes.insert(id.to_string(), first)
                    && let Some(list) = frames.get_mut(&gone.src)
                {
                    leave(list, left, stale, gone.size);
                    leave(list, left, stale, gone.frame);
                }
                let Some(node) = nodes.get_mut(id) else {
                    return drawn;
                };
                node
            }
        };
        if node.size != size {
            if let Some(list) = frames.get_mut(src) {
                leave(list, left, stale, node.size);
            }
            node.size = size;
            node.settles_at = now + SETTLE_MS;
        }
        let Some(size) = wanted else {
            if !settling.is_empty() {
                settling.remove(id);
            }
            if node.frame != 0 {
                if let Some(list) = frames.get_mut(src) {
                    leave(list, left, stale, node.frame);
                }
                node.frame = 0;
            }
            return drawn;
        };
        if !frames.contains_key(src) {
            frames.insert(src.to_string(), Vec::new());
        }
        let Some(list) = frames.get_mut(src) else {
            return drawn;
        };
        if list.iter().any(|frame| frame.size == size) {
            if !settling.is_empty() {
                settling.remove(id);
            }
        } else if now >= node.settles_at {
            let key = crate::exe_icon::frame_request(src, size);
            requests.push(key.clone());
            list.push(IconFrame {
                size,
                key,
                image: None,
                left: 0,
            });
            *stale = true;
            if !settling.is_empty() {
                settling.remove(id);
            }
        } else if let Some(at) = settling.get_mut(id) {
            *at = node.settles_at;
        } else {
            settling.insert(id.to_string(), node.settles_at);
        }
        // The frame of its size once loaded, else the loaded one nearest it.
        let frame = nearest(list, size, natural).map_or(0, |frame| frame.size);
        if node.frame != frame {
            leave(list, left, stale, node.frame);
            node.frame = frame;
        }
        list.iter()
            .find(|candidate| candidate.size == frame)
            .and_then(|frame| frame_drawn(frame, image, (fx, fy)))
            .unwrap_or(drawn)
    }

    /// When the first icon drawn while its size moved settles.
    pub(super) fn next_settle_ms(&self) -> Option<f64> {
        self.settling.values().copied().min_by(f64::total_cmp)
    }

    /// Drops the idle frames (those no node draws or waits for) past their bounds, the least
    /// recently left first. True when any went.
    fn evict(&mut self) -> bool {
        if !std::mem::take(&mut self.stale) {
            return false;
        }
        let gone: Vec<(String, u32)> = {
            let used: HashSet<(&str, u32)> = self
                .drawn
                .values()
                .flat_map(|node| {
                    [
                        (node.src.as_str(), node.size),
                        (node.src.as_str(), node.frame),
                    ]
                })
                .collect();
            let mut idle: Vec<(u64, &str, u32, usize)> = self
                .frames
                .iter()
                .flat_map(|(src, list)| {
                    list.iter()
                        .filter(|frame| !used.contains(&(src.as_str(), frame.size)))
                        .map(|frame| (frame.left, src.as_str(), frame.size, frame_bytes(frame)))
                })
                .collect();
            idle.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
            let mut kept: HashMap<&str, usize> = HashMap::default();
            let mut bytes = 0;
            idle.into_iter()
                .filter(|&(_, src, _, size)| {
                    let count = kept.entry(src).or_default();
                    let keep = *count < MAX_IDLE_FRAMES && bytes + size <= MAX_IDLE_FRAME_BYTES;
                    if keep {
                        *count += 1;
                        bytes += size;
                    }
                    !keep
                })
                .map(|(_, src, size, _)| (src.to_string(), size))
                .collect()
        };
        let evicted = !gone.is_empty();
        for (src, size) in gone {
            if let Some(list) = self.frames.get_mut(&src) {
                list.retain(|frame| frame.size != size);
                if list.is_empty() {
                    self.frames.remove(&src);
                }
            }
        }
        evicted
    }

    /// Bytes of the frames' pixels.
    pub(super) fn bytes(&self) -> usize {
        self.frames.values().flatten().map(frame_bytes).sum()
    }
}

impl Tree {
    /// Stores a sized icon frame from the image workers. A failed frame, or one the image
    /// cache's cap leaves no room for, stays empty and is not asked for again while a node is
    /// drawn at its size: the nearest frame loaded is drawn.
    pub(super) fn finish_icon_frame(&mut self, url: &str, result: Result<DecodedImage, String>) {
        let Some((size, src)) = crate::exe_icon::parse_frame_request(url) else {
            return;
        };
        if let Ok(DecodedImage { image, .. }) = result
            && let Some(frame) = self
                .icon_frames
                .frames
                .get_mut(src)
                .and_then(|frames| frames.iter_mut().find(|frame| frame.size == size))
            && self.images.room_for_frame(image.data.data().len())
        {
            frame.image = Some(image);
            self.images.frame_bytes = self.icon_frames.bytes();
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
    }

    /// Drops the idle frames past their bounds (`IconFrames::evict`).
    pub(super) fn evict_icon_frames(&mut self) {
        if self.icon_frames.evict() {
            self.images.frame_bytes = self.icon_frames.bytes();
        }
    }

    /// The clock moved: icons whose size has held long enough paint again, asking for the frame
    /// of that size.
    pub(super) fn settle_icon_frames(&mut self) {
        if self.icon_frames.settling.is_empty() {
            return;
        }
        let now = self.motion_time_ms;
        let mut due = Vec::new();
        self.icon_frames.settling.retain(|id, at| {
            let waits = *at > now;
            if !waits {
                due.push(id.clone());
            }
            waits
        });
        for id in due {
            self.mark_paint_changed(&id);
            self.dirty.paint = true;
        }
    }

    /// After an update: what removed nodes drew becomes idle, and the frames of sources the
    /// image cache let go go.
    pub(super) fn prune_icon_frames(&mut self) {
        let IconFrames {
            frames,
            drawn,
            settling,
            left,
            stale,
            ..
        } = &mut self.icon_frames;
        if frames.is_empty() && drawn.is_empty() {
            return;
        }
        let entries = &self.entries;
        let images = &self.images;
        let count = drawn.len();
        drawn.retain(|id, node| {
            let shown = images.contains_key(&node.src)
                && entries.get(id.as_str()).is_some_and(|entry| {
                    entry.node.kind == "image"
                        && entry.node.extra().image.is_none()
                        && entry.node.extra().src == node.src
                });
            if !shown && let Some(list) = frames.get_mut(&node.src) {
                leave(list, left, stale, node.size);
                leave(list, left, stale, node.frame);
            }
            shown
        });
        if drawn.len() != count {
            settling.retain(|id, _| drawn.contains_key(id));
        }
        frames.retain(|src, _| images.contains_key(src));
        self.icon_frames.evict();
        self.images.frame_bytes = self.icon_frames.bytes();
    }
}
