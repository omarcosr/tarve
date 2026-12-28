//! Decoded images by key, with their own (layout) size and a running count of the bytes their
//! pixels take; idle ones kept for a while, pixels a GPU texture holds given back.
use super::image_decode::{
    DecodeTarget, LocalJob, LocalSource, decode_local_here, is_remote_image, is_remote_url,
};
use super::image_load::load_image_data;
use super::*;

/** Images kept decoded after their last node goes away. */
const MAX_IDLE_IMAGES: usize = 256;
const MAX_IDLE_IMAGE_BYTES: usize = 32 * 1024 * 1024;

pub(super) struct CachedImage {
    /// The image's own size: layout uses it whatever size the pixels were decoded at.
    pub(super) natural: (u32, u32),
    /// `None` until decoded (or after the pixels were freed).
    pub(super) pixels: Option<ImageData>,
    /// Decoded on the image workers from a local source, so it can be decoded again at any
    /// size (`Prepared::Pending`).
    pub(super) deferred: bool,
}

#[derive(Default)]
pub(super) struct ImageCache {
    pub(super) entries: HashMap<String, CachedImage>,
    /// Bytes of the pixels held.
    pub(super) bytes: usize,
    /// A fetched image decoded below its size keeps its bytes, for a sharper copy without a new
    /// request (with the order kept in, oldest first to go). They count against
    /// `MAX_IMAGE_CACHE_BYTES` with the pixels and go first when the cap is reached, except an
    /// animated image's, which its frames decode from (one copy for all the nodes showing it).
    kept: HashMap<String, Kept>,
    kept_bytes: usize,
    kept_order: u64,
    /// Bytes of the shell icon frames' pixels (`IconFrames`): held beside the cache, they count
    /// against `MAX_IMAGE_CACHE_BYTES` with it.
    pub(super) frame_bytes: usize,
}

struct Kept {
    bytes: Arc<[u8]>,
    order: u64,
    animated: bool,
}

fn pixel_bytes(image: Option<&ImageData>) -> usize {
    image.map_or(0, |image| image.data.data().len())
}

impl ImageCache {
    pub(super) fn get(&self, key: &str) -> Option<&ImageData> {
        self.entries.get(key)?.pixels.as_ref()
    }
    pub(super) fn natural(&self, key: &str) -> Option<(u32, u32)> {
        self.entries.get(key).map(|entry| entry.natural)
    }
    pub(super) fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }
    pub(super) fn deferred(&self, key: &str) -> bool {
        self.entries.get(key).is_some_and(|entry| entry.deferred)
    }
    /// The longest side the pixels were decoded at.
    pub(super) fn decoded_side(&self, key: &str) -> Option<u32> {
        self.get(key).map(|image| image.width.max(image.height))
    }
    pub(super) fn put(&mut self, key: String, entry: CachedImage) {
        self.bytes += pixel_bytes(entry.pixels.as_ref());
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= pixel_bytes(old.pixels.as_ref());
        }
    }
    /// Stores `image` unless the cache would pass `MAX_IMAGE_CACHE_BYTES` with every other
    /// image's kept bytes given up.
    pub(super) fn insert(
        &mut self,
        key: String,
        image: ImageData,
        natural: (u32, u32),
        deferred: bool,
    ) -> Result<(), String> {
        let replaced = self
            .entries
            .get(&key)
            .map_or(0, |entry| pixel_bytes(entry.pixels.as_ref()));
        if !self.make_room((self.bytes - replaced) + pixel_bytes(Some(&image)), &key) {
            return Err(format!(
                "decoded image cache would exceed the {MAX_IMAGE_CACHE_BYTES} byte limit"
            ));
        }
        self.put(
            key,
            CachedImage {
                natural,
                pixels: Some(image),
                deferred,
            },
        );
        Ok(())
    }
    pub(super) fn remove(&mut self, key: &str) {
        if let Some(old) = self.entries.remove(key) {
            self.bytes -= pixel_bytes(old.pixels.as_ref());
        }
        self.drop_kept(key);
    }
    pub(super) fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        let bytes = &mut self.bytes;
        self.entries.retain(|key, entry| {
            let kept = keep(key);
            if !kept {
                *bytes -= pixel_bytes(entry.pixels.as_ref());
            }
            kept
        });
        let entries = &self.entries;
        let kept_bytes = &mut self.kept_bytes;
        self.kept.retain(|key, kept| {
            let keep = entries.contains_key(key);
            if !keep {
                *kept_bytes -= kept.bytes.len();
            }
            keep
        });
    }

    /// The bytes a sharper copy of a fetched image, or an animated image's frames, decode from.
    pub(super) fn kept(&self, key: &str) -> Option<Arc<[u8]>> {
        self.kept.get(key).map(|kept| kept.bytes.clone())
    }
    pub(super) fn kept_len(&self, key: &str) -> usize {
        self.kept.get(key).map_or(0, |kept| kept.bytes.len())
    }
    /// Keeps `bytes` for `key` if they fit under the cap with older ones given up; an animated
    /// image's stay until its image goes.
    pub(super) fn keep(&mut self, key: String, bytes: Arc<[u8]>, animated: bool) {
        self.drop_kept(&key);
        if !self.make_room(self.bytes + bytes.len(), &key) {
            return;
        }
        self.kept_order += 1;
        self.kept_bytes += bytes.len();
        self.kept.insert(
            key,
            Kept {
                bytes,
                order: self.kept_order,
                animated,
            },
        );
    }
    pub(super) fn drop_kept(&mut self, key: &str) {
        if let Some(kept) = self.kept.remove(key) {
            self.kept_bytes -= kept.bytes.len();
        }
    }
    /// Whether a shell icon frame of `bytes` fits under `MAX_IMAGE_CACHE_BYTES` with the rest,
    /// kept bytes given up for it.
    #[cfg(target_os = "windows")]
    pub(super) fn room_for_frame(&mut self, bytes: usize) -> bool {
        self.make_room(self.bytes + bytes, "")
    }
    /// Gives up kept bytes but an animated image's, oldest first and `key`'s last, until `held`
    /// bytes of pixels, the icon frames' and the rest kept fit under `MAX_IMAGE_CACHE_BYTES`.
    /// False when they cannot.
    fn make_room(&mut self, held: usize, key: &str) -> bool {
        let held = held + self.frame_bytes;
        if held + self.kept_bytes <= MAX_IMAGE_CACHE_BYTES {
            return true;
        }
        if held > MAX_IMAGE_CACHE_BYTES {
            return false;
        }
        let mut order: Vec<(bool, u64, String)> = self
            .kept
            .iter()
            .filter(|(_, kept)| !kept.animated)
            .map(|(other, kept)| (other == key, kept.order, other.clone()))
            .collect();
        order.sort_unstable();
        for (_, _, other) in order {
            if held + self.kept_bytes <= MAX_IMAGE_CACHE_BYTES {
                break;
            }
            self.drop_kept(&other);
        }
        true
    }
}

impl Tree {
    pub(super) fn prune_images(&mut self) {
        if !self.image_loads.is_empty() {
            let entries = &self.entries;
            self.image_loads.retain(|id, _| {
                entries.get(id).is_some_and(|entry| {
                    entry.node.kind == "image" && entry.node.extra().report_load
                })
            });
        }
        // Every image node is in `image_ids` (some there may be gone or changed kind).
        let used: HashSet<String> = self
            .image_ids
            .iter()
            .filter_map(|id| self.entries.get(id))
            .filter(|entry| entry.node.kind == "image")
            .filter_map(|entry| image_cache_key(&entry.node).map(str::to_string))
            .chain(self.canvases.image_keys().map(str::to_string))
            .collect();
        self.image_generation += 1;
        for key in &used {
            self.image_last_used
                .insert(key.clone(), self.image_generation);
        }
        // Images no node shows stay for a while (most recent first, within a count and byte
        // budget), so a row scrolling back does not decode again. A remote image also stays as
        // long as its pixels decoded whole would have, so it is never fetched again sooner.
        let mut idle: Vec<(u64, String, usize, usize)> = self
            .images
            .entries
            .iter()
            .filter(|(key, entry)| !used.contains(*key) && entry.pixels.is_some())
            .map(|(key, entry)| {
                let last = self.image_last_used.get(key).copied().unwrap_or(0);
                let pixels = pixel_bytes(entry.pixels.as_ref());
                let encoded = self.images.kept_len(key);
                // A texture holding the pixels: no bytes here, whole or not.
                let whole = if !entry.deferred && is_remote_url(key) && pixels > 0 {
                    entry.natural.0 as usize * entry.natural.1 as usize * 4
                } else {
                    pixels
                };
                (last, key.clone(), pixels + encoded, whole)
            })
            .collect();
        idle.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        let within_budget = |size: fn(&(u64, String, usize, usize)) -> usize| {
            let mut bytes = 0usize;
            idle.iter()
                .take(MAX_IDLE_IMAGES)
                .take_while(|entry| {
                    bytes += size(entry);
                    bytes <= MAX_IDLE_IMAGE_BYTES
                })
                .map(|entry| entry.1.clone())
                .collect::<Vec<_>>()
        };
        let mut kept: HashSet<String> = within_budget(|entry| entry.2).into_iter().collect();
        kept.extend(within_budget(|entry| entry.3));
        self.images
            .retain(|key| used.contains(key) || kept.contains(key));
        // A failed remote image is tried again once it is shown again.
        self.remote_images.retain(|url, _| used.contains(url));
        self.failed_images.retain(|key| used.contains(key));
        let images = &self.images;
        self.image_sources.retain(|key, _| images.contains_key(key));
        self.svg_images.retain(|key, _| images.contains_key(key));
        self.released_images.retain(|key| images.contains_key(key));
        self.animated_images
            .retain(|key, _| images.contains_key(key));
        self.image_last_used
            .retain(|key, _| images.contains_key(key));
        // Drawn sizes are of images shown; one shown again asks again (a failed sharper fetch too).
        self.image_drawn.retain(|key, _| used.contains(key));
        #[cfg(target_os = "windows")]
        self.prune_icon_frames();
    }

    /// Drops the decoded pixels of images a GPU renderer now holds as textures,
    /// keeping their size and format: the texture becomes the one copy. Those a canvas draws
    /// stay: a flattened past the renderer could not make is painted from them on the CPU.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn release_image_pixels(&mut self, keys: &[String]) {
        let canvas: HashSet<&str> = self.canvases.image_keys().collect();
        for key in keys {
            if canvas.contains(key.as_str()) {
                continue;
            }
            let Some(image) = self
                .images
                .entries
                .get_mut(key)
                .and_then(|entry| entry.pixels.as_mut())
            else {
                continue;
            };
            if image.data.data().is_empty() {
                continue;
            }
            self.images.bytes -= image.data.data().len();
            *image = ImageData {
                data: Blob::new(Arc::new(Vec::<u8>::new())),
                ..image.clone()
            };
            self.released_images.insert(key.clone());
        }
    }

    /// Decodes again images whose pixels were released (a texture was lost or evicted, or the
    /// frame is painted on the CPU), at the size they had. True when any came back.
    pub(crate) fn restore_image_pixels(&mut self, keys: &[String]) -> bool {
        let mut restored = false;
        for key in keys {
            if !self.released_images.remove(key) {
                continue;
            }
            let node = self
                .entries
                .values()
                .map(|entry| &entry.node)
                .find(|node| node.kind == "image" && image_cache_key(node) == Some(key.as_str()))
                .cloned();
            // A remote image decodes again from its kept bytes, or is fetched again the next time
            // it is painted.
            let kept = node
                .as_ref()
                .filter(|node| is_remote_image(node))
                .map(|_| self.images.kept(key));
            let Some(node) = node.filter(|_| kept.as_ref().is_none_or(Option::is_some)) else {
                self.images.remove(key);
                continue;
            };
            let deferred = self.images.deferred(key);
            let loaded = if deferred || kept.is_some() {
                let side = self.images.decoded_side(key).unwrap_or(u32::MAX);
                let source = match (kept, node.extra().image.as_deref()) {
                    (Some(bytes), _) => bytes.map(LocalSource::Bytes),
                    (None, Some(ImageSource::Encoded { .. })) => {
                        self.encoded_source(key, &node.id).map(LocalSource::Bytes)
                    }
                    (None, _) => Some(LocalSource::Path(node.extra().src.as_str().to_owned())),
                };
                source
                    .ok_or_else(String::new)
                    .and_then(|source| {
                        decode_local_here(&LocalJob {
                            key: key.clone(),
                            target: DecodeTarget::Side(side),
                            source,
                            natural: self.images.natural(key),
                        })
                    })
                    .map(|decoded| (decoded.image, decoded.natural))
            } else {
                load_image_data(&node).map(|image| {
                    let natural = (image.width, image.height);
                    (image, natural)
                })
            };
            match loaded {
                Ok((image, natural)) => {
                    // The file changed since it was decoded: its nodes take the new size.
                    if self.images.natural(key) != Some(natural) {
                        self.relayout_image(key);
                    }
                    self.images.put(
                        key.clone(),
                        CachedImage {
                            natural,
                            pixels: Some(image),
                            deferred,
                        },
                    );
                    restored = true;
                }
                Err(_) => self.images.remove(key),
            }
        }
        if restored {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        restored
    }

    pub(crate) fn restore_all_image_pixels(&mut self) -> bool {
        let keys: Vec<String> = self.released_images.iter().cloned().collect();
        self.restore_image_pixels(&keys)
    }

    pub(crate) fn released_image_keys(&self) -> &HashSet<String> {
        &self.released_images
    }

    /// Bytes of decoded pixels held in memory (not those only a GPU texture holds; shell icon
    /// frames included) and of encoded images kept for a decode.
    pub(crate) fn image_memory(&self) -> (usize, usize) {
        let pending: usize = self.image_sources.values().map(|bytes| bytes.len()).sum();
        (
            self.images.bytes + self.images.frame_bytes,
            self.images.kept_bytes + pending,
        )
    }

    /// Decoded images held (an image whose pixels a texture holds counts).
    #[cfg(test)]
    pub(crate) fn image_cache_len(&self) -> usize {
        self.images
            .entries
            .values()
            .filter(|entry| entry.pixels.is_some())
            .count()
    }
    #[cfg(test)]
    pub(crate) fn image_cache_bytes(&self, key: &str) -> Option<Vec<u8>> {
        self.images.get(key).map(|image| image.data.data().to_vec())
    }
}
