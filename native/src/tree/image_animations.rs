//! Animated images on screen. Each image node showing an animated GIF, APNG or WebP plays its own
//! frames on the motion clock while paints show it, from the one copy of the image's bytes the
//! image cache keeps. A paint that leaves it out (off screen, scrolled away, the window hidden)
//! holds its place in the animation as a pause does and drops its frames and decoder; shown
//! again, its frame is drawn again from the bytes and it plays on. Still images hold nothing here.
use super::image_frames::FrameDecoder;
use super::*;

/// A frame overdue by up to this long (a tick of a display or a video slower than the animation)
/// is caught up by decoding the frames that fell due before it. One overdue by more (the thread
/// was busy) shows the next frame, its delay counted from now: decoding every frame missed would
/// hold the tick up.
const CATCH_UP_MS: f64 = 1000.0;

/// One image node's animation: from its second frame on, the decoder compositing its frames and
/// the frame it shows.
pub(crate) struct ImageAnimation {
    /// The image it plays: a node given another source starts over.
    key: String,
    /// What its frames are drawn under: a texture of its own, apart from the image's first frame.
    texture: String,
    /// While it is shown past its first frame.
    decoder: Option<FrameDecoder>,
    /// The frame shown past the first (`None`: the first, the image's own pixels), while shown.
    frame: Option<ImageData>,
    /// Which frame of this play it is on, from 0.
    index: u32,
    /// Motion time the frame shown gives way to the next.
    next_at: f64,
    /// Plays finished.
    plays: u32,
    /// Its last play is over (or its frames failed to decode): the frame it ended on stays.
    ended: bool,
    /// Shown by the paint running (kept after it), and playing there (not paused).
    shown: bool,
    playing: bool,
    /// Paused or out of sight since: that time does not count toward the frame's delay.
    held_at: Option<f64>,
}

impl ImageAnimation {
    fn new(key: &str, id: &str, now: f64, first_frame_ms: f64) -> Self {
        Self {
            key: key.to_string(),
            texture: format!("{key}\0{id}"),
            decoder: None,
            frame: None,
            index: 0,
            next_at: now + first_frame_ms,
            plays: 0,
            ended: false,
            shown: false,
            playing: false,
            held_at: None,
        }
    }

    /// The frame it shows past the first, if it plays `key`, and the key it is drawn under.
    pub(super) fn frame_for(&self, key: &str) -> Option<(&str, &ImageData)> {
        if self.key != key {
            return None;
        }
        Some((&self.texture, self.frame.as_ref()?))
    }

    /// Out of sight: it keeps its place and gives back its pixels.
    fn hold(&mut self, now: f64) {
        self.decoder = None;
        self.frame = None;
        self.playing = false;
        self.held_at.get_or_insert(now);
    }
}

/// The frame `decoder` drew last, as the image a paint draws (its pixels shared, not copied).
fn drawn_frame(decoder: &FrameDecoder) -> ImageData {
    let (width, height) = decoder.size();
    ImageData {
        data: Blob::new(decoder.frame().clone()),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    }
}

impl Tree {
    /// Notes whether the image of `key` animates, as its decode found: how long its first frame
    /// shows.
    pub(super) fn mark_animated(&mut self, key: &str, first_frame_ms: Option<f64>) {
        if let Some(ms) = first_frame_ms {
            self.animated_images.insert(key.to_string(), ms);
        } else if !self.animated_images.is_empty() {
            self.animated_images.remove(key);
        }
    }

    /// A paint draws image `node` showing `key`: true when it plays or holds an animation, which
    /// keeps it painted every frame (`cache_taint`) so that each paint sees it shown. Paused
    /// before its first frame went by, or under reduced motion, it shows its first frame.
    pub(super) fn paint_animation(&mut self, node: &Node, key: &str) -> bool {
        let Some(&first_frame_ms) = self.animated_images.get(key) else {
            return false;
        };
        if crate::environment::reduced_motion() {
            self.image_animations.remove(&node.id);
            return false;
        }
        let now = self.motion_time_ms;
        let paused = node.extra().paused;
        if self
            .image_animations
            .get(&node.id)
            .is_none_or(|animation| animation.key != key)
        {
            if paused {
                return false;
            }
            self.image_animations.insert(
                node.id.clone(),
                ImageAnimation::new(key, &node.id, now, first_frame_ms),
            );
        }
        let Some(animation) = self.image_animations.get_mut(&node.id) else {
            return false;
        };
        animation.shown = true;
        animation.playing = !paused;
        match (paused, animation.held_at) {
            (true, None) => animation.held_at = Some(now),
            (false, Some(since)) => {
                animation.next_at += now - since;
                animation.held_at = None;
            }
            _ => {}
        }
        if animation.index > 0 && animation.frame.is_none() {
            // Shown again past its first frame: drawn again where it was, or on its first frame
            // for good.
            if self.start_decoder(&node.id).is_err()
                && let Some(animation) = self.image_animations.get_mut(&node.id)
            {
                animation.ended = true;
                animation.index = 0;
            }
        }
        true
    }

    /// After a paint: the animations it did not show hold where they are while their node shows
    /// the same image, and go once it does not.
    pub(super) fn keep_shown_animations(&mut self) {
        if self.image_animations.is_empty() {
            return;
        }
        let now = self.motion_time_ms;
        let entries = &self.entries;
        let animated = &self.animated_images;
        self.image_animations.retain(|id, animation| {
            if std::mem::take(&mut animation.shown) {
                return true;
            }
            let showing = animated.contains_key(&animation.key)
                && entries.get(id).is_some_and(|entry| {
                    entry.node.kind == "image"
                        && image_cache_key(&entry.node) == Some(animation.key.as_str())
                });
            if showing {
                animation.hold(now);
            }
            showing
        });
    }

    /// Hidden or minimized to the tray: animations hold where they are and give back their
    /// pixels.
    pub(super) fn hold_image_animations(&mut self) {
        let now = self.motion_time_ms;
        for animation in self.image_animations.values_mut() {
            animation.hold(now);
        }
    }

    /// When the next frame of an animated image playing on screen is due.
    pub(super) fn next_image_frame_ms(&self) -> Option<f64> {
        if self.image_animations_unseen {
            return None;
        }
        self.image_animations
            .values()
            .filter(|animation| animation.playing && !animation.ended)
            .map(|animation| animation.next_at)
            .min_by(f64::total_cmp)
    }

    /// An animated image on screen plays (seen or not).
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn plays_image_animations(&self) -> bool {
        self.image_animations
            .values()
            .any(|animation| animation.playing && !animation.ended)
    }

    /// The window is covered by others or minimized (or no longer): animated images hold their
    /// frame while nobody can see them. Seen again, a frame that fell due meanwhile shows, and its
    /// delay counts from then instead of replaying the frames nobody saw.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn set_image_animations_unseen(&mut self, unseen: bool) {
        // From the next tick: no tick moved the motion clock while nobody saw the window.
        self.image_animations_seen_again |= self.image_animations_unseen && !unseen;
        self.image_animations_unseen = unseen;
    }

    /// Moves each animated image playing on screen on to the frame due at the motion clock, by
    /// the time gone by: a tick longer than its frames' delays (a display or a video slower than
    /// the animation) skips the frames that fell between, as a browser does.
    pub(super) fn advance_image_animations(&mut self) {
        if self.image_animations_unseen {
            return;
        }
        let seen_again = std::mem::take(&mut self.image_animations_seen_again);
        if self.image_animations.is_empty() {
            return;
        }
        let now = self.motion_time_ms;
        if seen_again {
            // Paused or off screen meanwhile, they count the time they held when they play on.
            for animation in self.image_animations.values_mut() {
                if animation.held_at.is_none() {
                    animation.next_at = animation.next_at.max(now);
                }
            }
        }
        let due: Vec<String> = self
            .image_animations
            .iter()
            .filter(|(_, animation)| {
                animation.playing && !animation.ended && animation.next_at <= now
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            if self.step_animation(&id, now) {
                self.mark_paint_changed(&id);
                self.dirty.paint = true;
            }
        }
    }

    /// Gives `id`'s animation a decoder on the frame it is on, made from the bytes the image
    /// cache keeps for its image, and shows that frame past the first.
    fn start_decoder(&mut self, id: &str) -> Result<(), String> {
        let animation = self.image_animations.get(id).ok_or("it is gone")?;
        if animation.decoder.is_some() {
            return Ok(());
        }
        let bytes = self
            .images
            .kept(&animation.key)
            .ok_or("its bytes are gone")?;
        let mut decoder = FrameDecoder::new(bytes)?;
        if Some(decoder.size()) != self.images.natural(&animation.key) {
            return Err("its frames are not the size of its first".into());
        }
        for _ in 0..=animation.index {
            decoder.next_frame()?.ok_or("it has fewer frames")?;
        }
        let animation = self.image_animations.get_mut(id).ok_or("it is gone")?;
        if animation.index > 0 {
            animation.frame = Some(drawn_frame(&decoder));
        }
        animation.decoder = Some(decoder);
        Ok(())
    }

    /// Shows the frame of `id` due at `now`, decoding (not drawing) those due before it: false
    /// when the frame shown stays (the last play ended, or its frames failed to decode).
    fn step_animation(&mut self, id: &str, now: f64) -> bool {
        let started = self.start_decoder(id);
        let Some(animation) = self.image_animations.get_mut(id) else {
            return false;
        };
        let Some(decoder) = animation.decoder.as_mut().filter(|_| started.is_ok()) else {
            animation.ended = true;
            animation.index = 0;
            return false;
        };
        let catch_up = now - animation.next_at <= CATCH_UP_MS;
        let mut moved = false;
        // Every delay is over 10 ms (shown_delay): the loop ends.
        while animation.next_at <= now {
            let mut next = decoder.next_frame();
            if matches!(next, Ok(None)) {
                animation.plays += 1;
                if decoder
                    .plays()
                    .is_some_and(|plays| animation.plays >= plays)
                {
                    animation.ended = true;
                    break;
                }
                next = decoder.restart().and_then(|()| decoder.next_frame());
            }
            let Ok(Some(delay)) = next else {
                animation.ended = true;
                break;
            };
            animation.next_at += delay;
            if !catch_up && animation.next_at <= now {
                animation.next_at = now + delay;
            }
            moved = true;
        }
        if moved {
            animation.index = decoder.played() - 1;
            animation.frame = Some(drawn_frame(decoder));
        }
        moved
    }
}
