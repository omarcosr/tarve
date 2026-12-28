//! Android: the platform's MediaPlayer decodes and plays the sound (`dev.tarve.TarveVideo`,
//! packages/core/android/java), keeping picture and sound in sync on its clock. Pictures come
//! from an ImageReader as YUV 4:2:0, on the player's own thread; they are converted to RGBA
//! there (no larger than `MAX_SIDE`) and handed to the renderer in memory, and that thread
//! wakes the event loop. Only `timeupdate` runs on a 250 ms timer.

use super::{VideoFrame, VideoLoad, media_error};
use crate::event::{Event, MediaState, MediaTrack};
use crate::media::failure;
use jni::JNIEnv;
use jni::objects::{GlobalRef, JByteBuffer, JClass, JObject, JString, JValue};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
mod jni_callbacks;
#[allow(unused_imports)]
pub(crate) use jni_callbacks::*;

const TIME_UPDATE: Duration = Duration::from_millis(250);
/// Larger pictures are subsampled while converting: the renderer scales them anyway.
const MAX_SIDE: usize = 1280;
const CLASS: &str = "dev.tarve.TarveVideo";

/// What the player's threads leave for the event loop.
#[derive(Default)]
struct Shared {
    picture: Option<(u32, u32, Vec<u8>)>,
    events: Vec<(String, f64)>,
    /// Timed text MediaPlayer showed since the last tick (the newest wins).
    cue: Option<String>,
}

static PLAYERS: Mutex<Option<HashMap<i64, Arc<Mutex<Shared>>>>> = Mutex::new(None);
static NEXT_HANDLE: AtomicI64 = AtomicI64::new(1);
static WAKE: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();

fn shared(handle: i64) -> Option<Arc<Mutex<Shared>>> {
    PLAYERS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()?
        .get(&handle)
        .cloned()
}

fn wake() {
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

fn video_class<'local>(
    env: &mut JNIEnv<'local>,
    activity: &JObject,
) -> jni::errors::Result<JClass<'local>> {
    let loader = env
        .call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = env.new_string(CLASS)?;
    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )?
        .l()?;
    let class = JClass::from(class);
    static REGISTERED: OnceLock<()> = OnceLock::new();
    if REGISTERED.get().is_none() {
        env.register_native_methods(
            &class,
            &[
                jni::NativeMethod {
                    name: "nativeEvent".into(),
                    sig: "(JLjava/lang/String;D)V".into(),
                    fn_ptr: native_event as *mut std::ffi::c_void,
                },
                jni::NativeMethod {
                    name: "nativeCue".into(),
                    sig: "(JLjava/lang/String;)V".into(),
                    fn_ptr: native_cue as *mut std::ffi::c_void,
                },
                jni::NativeMethod {
                    name: "nativeFrame".into(),
                    sig: "(JIILjava/nio/ByteBuffer;Ljava/nio/ByteBuffer;Ljava/nio/ByteBuffer;III)V"
                        .into(),
                    fn_ptr: native_frame as *mut std::ffi::c_void,
                },
                jni::NativeMethod {
                    name: "nativeFrameRgba".into(),
                    sig: "(JIILjava/nio/ByteBuffer;I)V".into(),
                    fn_ptr: native_frame_rgba as *mut std::ffi::c_void,
                },
            ],
        )?;
        let _ = REGISTERED.set(());
    }
    Ok(class)
}

struct Player {
    handle: i64,
    object: GlobalRef,
    shared: Arc<Mutex<Shared>>,
    src: String,
    playing: bool,
    ended: bool,
    metadata: bool,
    duration: Option<f64>,
    size: (u32, u32),
    looped: bool,
    muted: bool,
    volume: f32,
    generation: u64,
    next_update: Option<Instant>,
    /// MediaPlayer's buffering percentage of the whole file (100 for a local one).
    buffered_percent: f64,
    /// Where `src` led after redirects (`filename`), known from `loadedmetadata`.
    url: Option<String>,
}

impl Player {
    fn new(load: &VideoLoad<'_>) -> Result<Self, String> {
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let shared = Arc::new(Mutex::new(Shared::default()));
        PLAYERS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(handle, shared.clone());
        let object = crate::android::with_env(|env, activity| {
            let class = video_class(env, activity)?;
            let src = env.new_string(load.src)?;
            let object = env.new_object(
                class,
                "(Landroid/content/Context;JLjava/lang/String;ZZF)V",
                &[
                    JValue::Object(activity),
                    JValue::Long(handle),
                    JValue::Object(&src),
                    JValue::Bool(u8::from(load.looped)),
                    JValue::Bool(u8::from(load.muted)),
                    JValue::Float(load.volume),
                ],
            )?;
            env.new_global_ref(object)
        });
        let object = match object {
            Ok(object) => object,
            Err(message) => {
                forget(handle);
                return Err(message);
            }
        };
        Ok(Self {
            handle,
            object,
            shared,
            src: load.src.to_string(),
            playing: false,
            ended: false,
            metadata: false,
            duration: None,
            size: (0, 0),
            looped: load.looped,
            muted: load.muted,
            volume: load.volume,
            generation: 0,
            next_update: None,
            buffered_percent: if load.src.contains("://") { 0.0 } else { 100.0 },
            url: None,
        })
    }

    fn call(
        &self,
        name: &str,
        sig: &str,
        args: &[JValue],
    ) -> Option<jni::objects::JValueOwned<'static>> {
        crate::android::with_env(|env, _| {
            let value = env.call_method(self.object.as_obj(), name, sig, args)?;
            // Primitive results only: nothing borrows the local frame.
            Ok(match value {
                jni::objects::JValueOwned::Double(d) => jni::objects::JValueOwned::Double(d),
                jni::objects::JValueOwned::Int(i) => jni::objects::JValueOwned::Int(i),
                _ => jni::objects::JValueOwned::Void,
            })
        })
        .ok()
    }

    /// MediaPlayer's audio tracks (`getTrackInfo`), as the protocol's `audioTracks`.
    fn audio_tracks(&self) -> Vec<MediaTrack> {
        self.tracks_json("audioTracks")
    }

    /// A JSON track list the Java side builds (`audioTracks`, `textTracks`).
    fn tracks_json(&self, method: &str) -> Vec<MediaTrack> {
        self.string(method)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn time(&self) -> f64 {
        self.call("position", "()D", &[])
            .and_then(|v| v.d().ok())
            .unwrap_or(0.0)
    }

    fn play(&mut self) -> bool {
        if self.playing {
            return false;
        }
        if self.ended {
            self.seek(0.0);
            self.ended = false;
        }
        self.playing = true;
        self.next_update = Some(Instant::now() + TIME_UPDATE);
        self.call("play", "()V", &[]);
        true
    }

    fn pause(&mut self) -> bool {
        if !self.playing {
            return false;
        }
        self.playing = false;
        self.next_update = None;
        self.call("pause", "()V", &[]);
        true
    }

    fn seek(&mut self, time: f64) {
        self.call("seek", "(D)V", &[JValue::Double(time.max(0.0))]);
    }

    fn set_rate(&mut self, rate: f64) {
        self.call(
            "rate",
            "(F)V",
            &[JValue::Float(rate.clamp(0.0625, 16.0) as f32)],
        );
    }

    fn set(&mut self, looped: Option<bool>, muted: Option<bool>, volume: Option<f64>) {
        self.looped = looped.unwrap_or(self.looped);
        self.muted = muted.unwrap_or(self.muted);
        self.volume = volume.map_or(self.volume, |v| v.clamp(0.0, 1.0) as f32);
        self.call(
            "set",
            "(ZZF)V",
            &[
                JValue::Bool(u8::from(self.looped)),
                JValue::Bool(u8::from(self.muted)),
                JValue::Float(self.volume),
            ],
        );
    }

    fn event(&self, id: &str, name: &str) -> Event {
        Event::Media(self.state(id, name))
    }

    fn state(&self, id: &str, name: &str) -> MediaState {
        let mut state = MediaState::new(id, name, self.time(), self.duration, !self.playing);
        state.video_width = Some(self.size.0);
        state.video_height = Some(self.size.1);
        state.buffered = self
            .duration
            .map(|duration| duration * (self.buffered_percent / 100.0).clamp(0.0, 1.0));
        if name == "loadedmetadata" {
            state.filename = Some(filename(self.url.as_deref().unwrap_or(&self.src)));
        }
        state
    }
}

fn forget(handle: i64) {
    if let Some(players) = PLAYERS.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        players.remove(&handle);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        forget(self.handle);
        self.call("release", "()V", &[]);
    }
}

pub(crate) struct Videos {
    players: HashMap<String, Player>,
    changed: Vec<(String, Option<VideoFrame>)>,
}

impl Videos {
    pub(crate) fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let _ = WAKE.set(Arc::new(wake));
        Self {
            players: HashMap::new(),
            changed: Vec::new(),
        }
    }

    pub(crate) fn handles(&self, id: &str) -> bool {
        self.players.contains_key(id)
    }

    /// MediaPlayer plays the sound itself (its clock keeps it in sync): no mixer.
    pub(crate) fn load<Mixer>(
        &mut self,
        id: &str,
        load: VideoLoad<'_>,
        _mixer: Option<Mixer>,
    ) -> Vec<Event> {
        if self.players.remove(id).is_some() {
            self.changed.push((id.to_string(), None));
        }
        match Player::new(&load) {
            Ok(player) => {
                self.players.insert(id.to_string(), player);
                Vec::new()
            }
            Err(message) => vec![media_error(id, failure(load.src, message))],
        }
    }

    pub(crate) fn set_text_track(&mut self, id: &str, index: Option<u32>) -> Vec<Event> {
        let Some(player) = self.players.get_mut(id) else {
            return vec![media_error(id, "media not loaded")];
        };
        player.call(
            "selectText",
            "(I)V",
            &[JValue::Int(index.map_or(-1, |i| i as i32))],
        );
        let mut tracks = player.state(id, "texttracks");
        tracks.text_tracks = Some(player.tracks_json("textTracks"));
        let mut cleared = player.state(id, "cuechange");
        cleared.cue_text = Some(String::new());
        vec![Event::Media(tracks), Event::Media(cleared)]
    }

    pub(crate) fn set_audio_track(&mut self, id: &str, index: u32) -> Vec<Event> {
        let Some(player) = self.players.get_mut(id) else {
            return vec![media_error(id, "media not loaded")];
        };
        player.call("selectAudio", "(I)V", &[JValue::Int(index as i32)]);
        let mut state = player.state(id, "audiotracks");
        state.audio_tracks = Some(player.audio_tracks());
        vec![Event::Media(state)]
    }

    pub(crate) fn set_rate(&mut self, id: &str, rate: f64) -> Vec<Event> {
        match self.players.get_mut(id) {
            Some(player) => {
                player.set_rate(rate);
                Vec::new()
            }
            None => vec![media_error(id, "media not loaded")],
        }
    }

    pub(crate) fn command(
        &mut self,
        id: &str,
        action: &str,
        time: Option<f64>,
        volume: Option<f64>,
        muted: Option<bool>,
        looped: Option<bool>,
    ) -> Vec<Event> {
        if action == "unload" {
            if self.players.remove(id).is_some() {
                self.changed.push((id.to_string(), None));
            }
            return Vec::new();
        }
        let Some(player) = self.players.get_mut(id) else {
            return vec![media_error(id, "media not loaded")];
        };
        let event = match action {
            "play" => player.play().then_some("play"),
            "pause" => player.pause().then_some("pause"),
            "seek" => {
                player.seek(time.unwrap_or(0.0));
                Some("seeking")
            }
            "set" => {
                player.set(looped, muted, volume);
                None
            }
            _ => None,
        };
        event
            .map(|name| vec![player.event(id, name)])
            .unwrap_or_default()
    }

    pub(crate) fn tick(&mut self, now: Instant) -> Vec<Event> {
        let mut out = Vec::new();
        let mut failed = Vec::new();
        for (id, player) in &mut self.players {
            let (picture, events, cue) = {
                let mut shared = player.shared.lock().unwrap_or_else(|p| p.into_inner());
                (
                    shared.picture.take(),
                    std::mem::take(&mut shared.events),
                    shared.cue.take(),
                )
            };
            if let Some(text) = cue {
                let mut state = player.state(id, "cuechange");
                state.cue_text = Some(crate::video::text_cues::clean(&text));
                out.push(Event::Media(state));
            }
            for (event, value) in events {
                match event.as_str() {
                    "loadedmetadata" => {
                        player.metadata = true;
                        player.duration = (value > 0.0).then_some(value);
                        let width = player
                            .call("width", "()I", &[])
                            .and_then(|v| v.i().ok())
                            .unwrap_or(0);
                        let height = player
                            .call("height", "()I", &[])
                            .and_then(|v| v.i().ok())
                            .unwrap_or(0);
                        player.size = (width.max(0) as u32, height.max(0) as u32);
                        player.url = player.string("url");
                        out.push(player.event(id, "loadedmetadata"));
                        out.push(player.event(id, "canplay"));
                        let tracks = player.audio_tracks();
                        if !tracks.is_empty() {
                            let mut state = player.state(id, "audiotracks");
                            state.audio_tracks = Some(tracks);
                            out.push(Event::Media(state));
                        }
                        let texts = player.tracks_json("textTracks");
                        if !texts.is_empty() {
                            let mut state = player.state(id, "texttracks");
                            state.text_tracks = Some(texts);
                            out.push(Event::Media(state));
                        }
                    }
                    "waiting" | "canplay" => out.push(player.event(id, &event)),
                    "progress" => {
                        let changed = (value - player.buffered_percent).abs() >= 1.0;
                        player.buffered_percent = value;
                        if changed {
                            out.push(player.event(id, "progress"));
                        }
                    }
                    "seeked" => out.push(player.event(id, "seeked")),
                    "ended" => {
                        player.playing = false;
                        player.ended = true;
                        player.next_update = None;
                        out.push(player.event(id, "pause"));
                        out.push(player.event(id, "ended"));
                    }
                    // "error:<reason>": TarveVideo names it (an HTTP status, MediaPlayer's codes).
                    error if error.starts_with("error") => {
                        let reason = error.strip_prefix("error:").map_or_else(
                            || format!("the video could not be played (MediaPlayer error {value})"),
                            str::to_string,
                        );
                        failed.push((id.clone(), failure(&player.src, reason)));
                    }
                    _ => {}
                }
            }
            if let Some((width, height, pixels)) = picture {
                player.generation += 1;
                let (shown_w, shown_h) = if player.size.0 > 0 {
                    player.size
                } else {
                    (width, height)
                };
                self.changed.push((
                    id.clone(),
                    Some(VideoFrame {
                        width: shown_w,
                        height: shown_h,
                        generation: player.generation,
                        pixels: Some(ImageData {
                            width,
                            height,
                            format: ImageFormat::Rgba8,
                            alpha_type: ImageAlphaType::Alpha,
                            data: Blob::new(Arc::new(pixels)),
                        }),
                    }),
                ));
            }
            if player.playing && player.next_update.is_some_and(|at| at <= now) {
                player.next_update = Some(now + TIME_UPDATE);
                out.push(player.event(id, "timeupdate"));
            }
        }
        for (id, message) in failed {
            self.players.remove(&id);
            self.changed.push((id.clone(), None));
            out.push(media_error(&id, message));
        }
        out
    }

    pub(crate) fn take_frames(&mut self) -> Vec<(String, Option<VideoFrame>)> {
        std::mem::take(&mut self.changed)
    }

    /// Pictures arrive at the video's own size (at most MAX_SIDE); the renderer scales them.
    pub(crate) fn set_display_sizes(&mut self, _sizes: impl Fn(&str) -> Option<(u32, u32)>) {}

    pub(crate) fn take_repaint(&mut self) -> Vec<String> {
        Vec::new()
    }

    pub(crate) fn set_visible(&mut self, _visible: impl Fn(&str) -> bool) {}

    /// Only `timeupdate` needs a timer; pictures and player events wake the loop.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.players
            .values()
            .filter_map(|player| player.next_update)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::Yuv;

    #[test]
    fn yuv_converts_to_rgba_and_subsamples_large_pictures() {
        let (y, u, v) = (vec![235_u8; 4], vec![128_u8; 1], vec![128_u8; 1]);
        let picture = Yuv {
            width: 2,
            height: 2,
            y: &y,
            u: &u,
            v: &v,
            y_row: 2,
            uv_row: 1,
            uv_pixel: 1,
        }
        .to_rgba()
        .unwrap();
        assert_eq!((picture.0, picture.1), (2, 2));
        assert_eq!(&picture.2[..4], &[255, 255, 255, 255]);
        let big = vec![16_u8; 2560 * 2];
        let chroma = vec![128_u8; 1280];
        let small = Yuv {
            width: 2560,
            height: 2,
            y: &big,
            u: &chroma,
            v: &chroma,
            y_row: 2560,
            uv_row: 1280,
            uv_pixel: 1,
        }
        .to_rgba()
        .unwrap();
        assert_eq!((small.0, small.1), (1280, 1));
        assert_eq!(&small.2[..4], &[0, 0, 0, 255]);
    }
}
