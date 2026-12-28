//! What fills the image cache. Before each paint the images on screen and within a page of it
//! are planned (`Tree::plan_images`): local ones decode on the image workers at the size they are
//! drawn. Remote ones are asked of the runtime's fetchers once a paint draws them without pixels
//! (`Tree::want_painted_remote_images`).
use super::image_cache::CachedImage;
use super::image_decode::*;
use super::*;

#[cfg(test)]
mod testing;

fn overlaps(rect: BoxRect, area: BoxRect) -> bool {
    rect.x0 <= area.x1 && rect.x1 >= area.x0 && rect.y0 <= area.y1 && rect.y1 >= area.y0
}

/// How the planner gets a wanted image.
enum Source {
    /// A remote image's bytes, kept after a decode below its size.
    Kept,
    Path(String),
    /// Encoded bytes on this node.
    Encoded(String),
}

/// Grows `wanted` to also cover `other` (the same image drawn at another size).
fn larger(wanted: DecodeTarget, other: DecodeTarget) -> DecodeTarget {
    match (wanted, other) {
        (DecodeTarget::Side(a), DecodeTarget::Side(b)) => DecodeTarget::Side(a.max(b)),
        (
            DecodeTarget::Box {
                width: aw,
                height: ah,
                contain: a,
            },
            DecodeTarget::Box {
                width: bw,
                height: bh,
                contain: b,
            },
        ) => DecodeTarget::Box {
            width: aw.max(bw),
            height: ah.max(bh),
            contain: a && b,
        },
        _ => wanted,
    }
}

impl Tree {
    /// Puts what an image node's source gave into the cache (see `prepare_image`).
    pub(super) fn store_prepared(&mut self, id: &str, key: String, prepared: Prepared) {
        self.released_images.remove(&key);
        if !self.svg_images.is_empty() {
            self.svg_images.remove(&key);
        }
        match prepared {
            Prepared::Decoded(image) => {
                self.image_sources.remove(&key);
                let natural = (image.width, image.height);
                if let Err(message) = self.images.insert(key.clone(), image, natural, false) {
                    self.images.remove(&key);
                    self.warnings.push(format!("Image '{id}': {message}"));
                }
            }
            Prepared::Svg(image, scene) => {
                self.store_prepared(id, key.clone(), Prepared::Decoded(image));
                if self.images.contains_key(&key) {
                    self.svg_images.insert(key, scene);
                }
            }
            Prepared::Pending(natural, bytes) => {
                match bytes {
                    Some(bytes) => self.image_sources.insert(key.clone(), bytes),
                    None => self.image_sources.remove(&key),
                };
                self.images.put(
                    key,
                    CachedImage {
                        natural,
                        pixels: None,
                        deferred: true,
                    },
                );
            }
        }
    }

    /// Before a paint at `scale`: what each image needs decoded. A local image on screen with no
    /// pixels yet decodes now (on the workers and this thread), so a frame shows it as when it
    /// decoded with the update, never a placeholder. Images within a page of the window, and
    /// sharper decodes of ones shown, are left to the workers; queued ones no longer wanted are
    /// dropped.
    pub(super) fn plan_images(&mut self, scale: f64) {
        self.collect_decoded_images();
        let window = self.entries[&self.root].rect;
        let near = self.near_with_overlays(window.inflate(window.width(), window.height()));
        let entries = &self.entries;
        self.image_ids.retain(|id| {
            entries
                .get(id)
                .is_some_and(|entry| entry.node.kind == "image")
        });
        // Per key: how far from the window it is (0: shown), the size it needs, its source.
        let mut wants: HashMap<String, (f64, DecodeTarget, Source)> = HashMap::default();
        for id in &self.image_ids {
            let entry = &self.entries[id];
            let node = &entry.node;
            let Some(key) = image_cache_key(node) else {
                continue;
            };
            let source = if is_remote_image(node) {
                // Decoded below its size before: its bytes give a sharper copy, no new request.
                if self.remote_images.contains_key(key) || self.images.kept_len(key) == 0 {
                    continue;
                }
                Source::Kept
            } else if self.images.deferred(key) && !self.failed_images.contains(key) {
                match node.extra().image.as_deref() {
                    Some(ImageSource::Encoded { .. }) => Source::Encoded(id.clone()),
                    _ => Source::Path(node.extra().src.as_str().to_owned()),
                }
            } else {
                continue;
            };
            let natural = self.images.natural(key);
            let rect = entry.rect;
            if natural.is_some() && (rect.width() <= 0.0 || rect.height() <= 0.0) {
                continue;
            }
            let mut exact = DecodeTarget::exact(
                (rect.width() * scale, rect.height() * scale),
                node.extra().fit == "contain",
            );
            // Drawn larger by a transform the layout does not see (`painted_with_pixels`).
            if let Some(drawn) = self.image_drawn.get(key) {
                exact = larger(exact, *drawn);
            }
            if let (Some(natural), Some(have)) = (natural, self.images.decoded_side(key))
                && have >= exact.side(natural)
            {
                continue;
            }
            let Some(rect) = self.visible_rect(id) else {
                continue;
            };
            let shown = overlaps(rect, window);
            if !shown && !overlaps(rect, near) {
                continue;
            }
            let gap = if shown {
                0.0
            } else {
                (rect.y0 - window.y1).max(window.y0 - rect.y1).max(0.0)
                    + (rect.x0 - window.x1).max(window.x0 - rect.x1).max(0.0)
            };
            let target = exact.stepped(natural);
            wants
                .entry(key.to_string())
                .and_modify(|want| {
                    want.0 = want.0.min(gap);
                    want.1 = larger(want.1, target);
                })
                .or_insert((gap, target, source));
        }
        let mut local = Vec::new();
        let mut waits = Vec::new();
        self.image_visible.clear();
        for (key, (gap, target, source)) in wants {
            let shown = gap == 0.0;
            if shown {
                self.image_visible.insert(key.clone());
            }
            let source = match source {
                Source::Path(path) => LocalSource::Path(path),
                Source::Kept => match self.images.kept(&key) {
                    Some(bytes) => LocalSource::Bytes(bytes),
                    None => continue,
                },
                Source::Encoded(id) => match self.encoded_source(&key, &id) {
                    Some(bytes) => LocalSource::Bytes(bytes),
                    None => continue,
                },
            };
            let job = LocalJob {
                natural: self.images.natural(&key),
                key,
                target,
                source,
            };
            // Without worker threads (WebAssembly) nothing decodes in the background: a sharper
            // copy of what is shown decodes for this frame too.
            if shown && (self.images.get(&job.key).is_none() || !self.image_loader.background()) {
                waits.push(job.clone());
            }
            local.push((gap, job));
        }
        // Nearest first.
        local.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.key.cmp(&b.1.key)));
        self.image_loader
            .set_wanted(local.into_iter().map(|(_, job)| job).collect());
        if !waits.is_empty() {
            let done = self.image_loader.wait_for(&waits);
            self.store_decoded(done);
        }
    }

    /// After a paint: the remote images wanted are those it drew without pixels, and those wanted
    /// before still on screen and not done yet (a partial paint leaves them out), in that order.
    /// Nothing is fetched before a paint draws it, as `loading="lazy"`.
    pub(super) fn want_painted_remote_images(&mut self) {
        let painted = std::mem::take(&mut self.remote_painted);
        let window = self.near_with_overlays(self.entries[&self.root].rect);
        let mut on_screen: HashSet<&str> = HashSet::default();
        if !self.remote_last.is_empty() {
            for id in &self.image_ids {
                let Some(entry) = self.entries.get(id) else {
                    continue;
                };
                if is_remote_image(&entry.node)
                    && self
                        .visible_rect(id)
                        .is_some_and(|rect| overlaps(rect, window))
                {
                    on_screen.insert(entry.node.extra().src.as_str());
                }
            }
        }
        let mut wanted: Vec<RemoteJob> = self
            .remote_last
            .iter()
            .filter(|job| {
                on_screen.contains(job.url.as_str()) && !self.remote_images.contains_key(&job.url)
            })
            .cloned()
            .collect();
        for job in painted {
            if !wanted.contains(&job) {
                wanted.push(job);
            }
        }
        if wanted != self.remote_last {
            self.remote_last.clone_from(&wanted);
            self.remote_wanted = Some(wanted);
        }
    }

    /// A paint reaches `node` (its box `rect`, drawn by `transform`): it asks for the pixels it
    /// has not got, or sharper ones, and tells a node reporting loads of the first it has.
    pub(super) fn image_painted(
        &mut self,
        node: &Node,
        key: &str,
        rect: BoxRect,
        transform: Affine,
    ) {
        let [a, b, c, d, ..] = transform.as_coeffs();
        let device = (
            rect.width() * (a * a + b * b).sqrt(),
            rect.height() * (c * c + d * d).sqrt(),
        );
        if self.images.get(key).is_none() {
            self.painted_without_pixels(node, key, device);
        } else {
            self.painted_with_pixels(node, key, device);
        }
        // A local image without pixels decodes just now, for this paint.
        if node.extra().report_load && self.images.get(key).is_some() {
            self.image_loaded(node, key);
        }
    }

    /// A paint draws `node` over `device` pixels without pixels for it: on screen, perhaps moved
    /// there by a transform the plan does not see. A local image decodes now, as it did with the
    /// update, so it never shows a placeholder; a remote one is asked for after the paint.
    pub(super) fn painted_without_pixels(&mut self, node: &Node, key: &str, device: (f64, f64)) {
        if is_remote_image(node) {
            if !self.remote_images.contains_key(key)
                && self.images_painted_missing.insert(key.to_string())
            {
                self.remote_painted.push(RemoteJob {
                    url: key.to_string(),
                    target: DecodeTarget::exact(device, node.extra().fit == "contain")
                        .stepped(None),
                });
            }
            return;
        }
        if !self.images.deferred(key) || self.failed_images.contains(key) {
            return;
        }
        let Some(source) = self.local_source(node, key) else {
            return;
        };
        let natural = self.images.natural(key);
        let job = LocalJob {
            key: key.to_string(),
            target: DecodeTarget::exact(device, node.extra().fit == "contain").stepped(natural),
            source,
            natural,
        };
        let result = decode_local_here(&job);
        self.store_decoded(vec![(job, result)]);
    }

    /// A paint draws `node` over `device` pixels with pixels decoded smaller than that needs:
    /// scaled up by a transform the plan does not see (a hover `scale`). A sharper copy decodes
    /// in the background (with no worker threads, now, for this frame), and the plan keeps
    /// wanting it while it is drawn so.
    pub(super) fn painted_with_pixels(&mut self, node: &Node, key: &str, device: (f64, f64)) {
        let (Some(natural), Some(have)) = (self.images.natural(key), self.images.decoded_side(key))
        else {
            return;
        };
        let drawn = DecodeTarget::exact(device, node.extra().fit == "contain");
        let target = drawn.stepped(Some(natural));
        // A layout is due (its size changed this frame): the box drawn is the old size's.
        if self.dirty.layout
            || have >= drawn.side(natural)
            || self.failed_images.contains(key)
            || self
                .image_drawn
                .get(key)
                .is_some_and(|old| old.stepped(Some(natural)) == target)
        {
            return;
        }
        self.image_drawn.insert(key.to_string(), drawn);
        let Some(source) = self.local_source(node, key) else {
            // A remote image whose kept bytes went under the cache's cap: fetched again, painted.
            if is_remote_image(node) && !self.remote_images.contains_key(key) {
                self.remote_painted.push(RemoteJob {
                    url: key.to_string(),
                    target,
                });
            }
            return;
        };
        let job = LocalJob {
            key: key.to_string(),
            target,
            source,
            natural: Some(natural),
        };
        if self.image_loader.background() {
            self.image_loader.want_also(vec![job]);
        } else {
            let result = decode_local_here(&job);
            self.store_decoded(vec![(job, result)]);
        }
    }

    /// Where `node`'s pixels decode from again: a local file, base64 bytes, or the bytes a
    /// remote image was fetched with (`None` when it kept none).
    fn local_source(&mut self, node: &Node, key: &str) -> Option<LocalSource> {
        if is_remote_image(node) {
            return self.images.kept(key).map(LocalSource::Bytes);
        }
        if !self.images.deferred(key) {
            return None;
        }
        match node.extra().image.as_deref() {
            Some(ImageSource::Encoded { .. }) => {
                self.encoded_source(key, &node.id).map(LocalSource::Bytes)
            }
            _ => Some(LocalSource::Path(node.extra().src.as_str().to_owned())),
        }
    }

    /// Remote images the last paint drew without pixels that are not failed: what the web host
    /// fetches (`WebTree::take_remote_image_requests`).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn painted_remote_images(&self) -> impl Iterator<Item = &String> {
        self.images_painted_missing
            .iter()
            .filter(|url| !self.remote_images.contains_key(*url))
    }

    /// The bytes of an encoded image a node carries, kept until its decode is done.
    pub(super) fn encoded_source(&mut self, key: &str, id: &str) -> Option<Arc<[u8]>> {
        if let Some(bytes) = self.image_sources.get(key) {
            return Some(bytes.clone());
        }
        let Some(ImageSource::Encoded { data, .. }) =
            self.entries.get(id)?.node.extra().image.as_deref()
        else {
            return None;
        };
        let bytes: Arc<[u8]> = Arc::from(encoded_bytes(data).ok()?);
        self.image_sources.insert(key.to_string(), bytes.clone());
        Some(bytes)
    }

    /// Called from a worker when decodes wait to be taken (`collect_decoded_images`).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn set_image_notify(&self, notify: crate::image_loader::Notify) {
        self.image_loader.set_notify(notify);
    }

    /// How the host hears of each remote image source an update gives a node, before a paint
    /// asks for it (`net::prefetch` looks up its proxy meanwhile); none: nothing. Not of the
    /// sources nodes hold already: the first document's images are asked about when painted,
    /// so nothing is looked up before the first frame.
    #[cfg(all(not(target_arch = "wasm32"), feature = "net"))]
    pub(crate) fn set_remote_image_hook(&mut self, hook: fn(&str)) {
        self.remote_image_named = hook;
    }

    /// Takes what the image workers finished. True when an image on screen changed.
    pub(crate) fn collect_decoded_images(&mut self) -> bool {
        let done = self.image_loader.take_done();
        self.store_decoded(done)
    }

    fn store_decoded(&mut self, done: Vec<(LocalJob, Result<DecodedImage, String>)>) -> bool {
        let mut changed = false;
        for (job, result) in done {
            let key = job.key;
            if !self.images.contains_key(&key) {
                continue;
            }
            // Not deferred: a remote image decoded again from its kept bytes.
            let deferred = self.images.deferred(&key);
            match result {
                Ok(DecodedImage {
                    image,
                    natural,
                    encoded,
                    animated,
                    ..
                }) => {
                    let held = self.images.natural(&key);
                    // Another size than the job was made for: of a source replaced since (dropped).
                    // Another size than its header said when the job was: the file changed since
                    // it was read, and the decode gives its size now (taken, laid out again).
                    let resized = held != Some(natural);
                    if (resized && job.natural != held)
                        || (!resized
                            && self
                                .images
                                .decoded_side(&key)
                                .is_some_and(|have| have >= image.width.max(image.height)))
                    {
                        continue;
                    }
                    let side = image.width.max(image.height);
                    if let Err(message) = self.images.insert(key.clone(), image, natural, deferred)
                    {
                        self.fail_decode(&key, deferred);
                        self.warnings.push(format!("Image '{key}': {message}"));
                        continue;
                    }
                    self.released_images.remove(&key);
                    match encoded {
                        Some(bytes) => self.images.keep(key.clone(), bytes, true),
                        None if deferred => self.images.drop_kept(&key),
                        None => {}
                    }
                    self.mark_animated(&key, animated);
                    if deferred {
                        self.image_sources.remove(&key);
                    } else if side >= natural.0.max(natural.1) && animated.is_none() {
                        // Whole now: the bytes would give no sharper copy (an animation's frames
                        // still decode from them).
                        self.images.drop_kept(&key);
                    }
                    if resized {
                        self.relayout_image(&key);
                        changed = true;
                    }
                    self.image_last_used
                        .insert(key.clone(), self.image_generation);
                    changed |= self.image_visible.contains(&key);
                }
                Err(message) => {
                    self.images.remove(&key);
                    self.image_sources.remove(&key);
                    self.fail_decode(&key, deferred);
                    self.relayout_image(&key);
                    self.image_failed(&key, &message);
                    changed = true;
                }
            }
        }
        if changed {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        changed
    }

    /// The nodes showing `key` are measured again: its size changed, or it failed.
    pub(super) fn relayout_image(&mut self, key: &str) {
        for (id, entry) in &mut self.entries {
            if entry.node.kind == "image" && image_cache_key(&entry.node) == Some(key) {
                entry.measure_dirty = true;
                self.dirty_entries.insert(id);
            }
        }
        self.image_drawn.remove(key);
        self.dirty.layout = true;
        self.dirty.full = true;
    }

    /// Not decoded again while it stays shown (`prune_images` forgets it once it is not).
    fn fail_decode(&mut self, key: &str, deferred: bool) {
        if deferred {
            self.failed_images.insert(key.to_string());
        } else {
            self.remote_images
                .insert(key.to_string(), RemoteImageState::Failed);
        }
    }

    /// Hidden or minimized to the tray: gives back the pixels of images decoded from local
    /// sources, keeping their sizes so nothing moves (the first frame shown decodes what it
    /// shows), and every image no node shows.
    pub(crate) fn free_decoded_images(&mut self) {
        self.image_loader.set_wanted(Vec::new());
        drop(self.image_loader.take_done());
        let used: HashSet<String> = self
            .entries
            .values()
            .filter(|entry| entry.node.kind == "image")
            .filter_map(|entry| image_cache_key(&entry.node).map(str::to_string))
            .collect();
        self.images.retain(|key| used.contains(key));
        let mut freed = 0;
        let mut emptied = Vec::new();
        for (key, entry) in &mut self.images.entries {
            if entry.deferred
                && let Some(pixels) = entry.pixels.take()
            {
                freed += pixels.data.data().len();
                emptied.push(key.clone());
            }
        }
        self.images.bytes -= freed;
        // An animated image's bytes come back with its decode.
        for key in emptied {
            self.images.drop_kept(&key);
        }
        // Remote images keep their pixels, and the bytes a sharper copy or their frames decode
        // from; base64 bytes come from their nodes again.
        self.image_sources.clear();
        self.image_drawn.clear();
        self.hold_image_animations();
        let images = &self.images;
        self.released_images.retain(|key| images.get(key).is_some());
        self.image_last_used
            .retain(|key, _| images.contains_key(key));
        self.image_visible.clear();
        self.remote_last.clear();
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }

    /// The remote images wanted now, most wanted first, when that changed since the last call.
    pub(crate) fn take_remote_image_requests(&mut self) -> Option<Vec<RemoteJob>> {
        self.remote_wanted.take()
    }

    /// Shell icon frames to render on the image workers (see `icon_frame`).
    pub(crate) fn take_icon_frame_requests(&mut self) -> Vec<String> {
        std::mem::take(&mut self.remote_requests)
    }

    /// Tells every image node showing `key` that it failed (`imageError`, `onError` in JS);
    /// with no such node it is an app warning instead.
    fn image_failed(&mut self, key: &str, message: &str) {
        let nodes: Vec<(String, String)> = self
            .entries
            .values()
            .filter(|entry| entry.node.kind == "image" && image_cache_key(&entry.node) == Some(key))
            .map(|entry| {
                (
                    entry.node.id.clone(),
                    entry.node.extra().src.as_str().to_owned(),
                )
            })
            .collect();
        if nodes.is_empty() {
            self.warnings.push(format!("Image '{key}': {message}"));
        }
        for (id, src) in nodes {
            self.pending_layout_events
                .push(Event::ImageError(crate::event::ImageError {
                    id,
                    message: message.to_string(),
                    src,
                }));
        }
    }

    /// A paint drew `node`'s pixels of `key` (or would have, but for `opacity: 0`): the first
    /// time for this source, it tells the
    /// node (`imageLoad`, `onLoad` in JS) with the image's natural size.
    pub(super) fn image_loaded(&mut self, node: &Node, key: &str) {
        if self
            .image_loads
            .get(&node.id)
            .is_some_and(|reported| reported == key)
        {
            return;
        }
        let Some((width, height)) = self.images.natural(key) else {
            return;
        };
        self.image_loads.insert(node.id.clone(), key.to_string());
        self.pending_layout_events
            .push(Event::ImageLoad(crate::event::ImageLoad {
                height,
                id: node.id.clone(),
                src: node.extra().src.as_str().to_owned(),
                width,
            }));
    }

    /// Stores a fetched remote image and lays out the nodes showing it again.
    pub(crate) fn finish_remote_image(
        &mut self,
        url: String,
        result: Result<DecodedImage, String>,
    ) {
        #[cfg(target_os = "windows")]
        if crate::exe_icon::parse_frame_request(&url).is_some() {
            return self.finish_icon_frame(&url, result);
        }
        // Done: no longer wanted (a sharper fetch of an image with pixels stays wanted until then).
        self.remote_last.retain(|job| job.url != url);
        let DecodedImage {
            image,
            natural,
            encoded,
            animated,
            svg,
        } = match result {
            Ok(decoded) => decoded,
            // A sharper copy of an image shown: it stays as it is, tried again once drawn at
            // another size or shown again.
            Err(_) if self.images.get(&url).is_some() => return,
            Err(message) => {
                self.remote_images
                    .insert(url.clone(), RemoteImageState::Failed);
                self.image_failed(&url, &message);
                self.draw_waiting_canvases();
                return;
            }
        };
        self.remote_images.remove(&url);
        // Drawn larger while this fetch ran (one fetch per URL at a time): the next paint asks again.
        let drawn = self.image_drawn.remove(&url);
        if drawn.is_some() {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        if self
            .images
            .decoded_side(&url)
            .is_some_and(|have| have >= image.width.max(image.height))
        {
            return;
        }
        let resized = self.images.natural(&url) != Some(natural);
        if let Err(message) = self.images.insert(url.clone(), image, natural, false) {
            // A sharper copy the cache has no room for: as a failed sharper fetch.
            if self.images.get(&url).is_some() {
                if let Some(drawn) = drawn {
                    self.image_drawn.insert(url, drawn);
                }
                return;
            }
            self.remote_images
                .insert(url.clone(), RemoteImageState::Failed);
            self.image_failed(&url, &message);
            self.draw_waiting_canvases();
            return;
        }
        match encoded {
            Some(bytes) => self.images.keep(url.clone(), bytes, animated.is_some()),
            None => self.images.drop_kept(&url),
        }
        self.mark_animated(&url, animated);
        match svg {
            Some(scene) => {
                self.svg_images.insert(url.clone(), scene);
            }
            None if !self.svg_images.is_empty() => {
                self.svg_images.remove(&url);
            }
            None => {}
        }
        self.released_images.remove(&url);
        self.image_last_used
            .insert(url.clone(), self.image_generation);
        if resized {
            for (id, entry) in &mut self.entries {
                if entry.node.kind == "image"
                    && entry.node.extra().image.is_none()
                    && entry.node.extra().src == url
                {
                    entry.measure_dirty = true;
                    self.dirty_entries.insert(id);
                }
            }
            self.dirty.layout = true;
            self.dirty.full = true;
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }
}
