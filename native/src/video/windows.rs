//! Windows: Media Foundation's Media Engine in frame-server mode. The engine
//! decodes (on the GPU, through the D3D11 device it is given) and keeps picture
//! and sound in sync; each new picture is copied by the GPU into a texture the
//! renderer samples. With the D3D11 renderer that texture lives on the
//! renderer's own device: no copy through memory. Other renderers get the
//! picture read back into memory.

use super::windows_reader::{AudioTrack, ReaderPlayer, Resume, TrackIds, audio_codec};
use super::windows_shared::win;
use super::windows_stream::{RemoteStream, VIDEO_WINDOW, content_type, streamable};
use super::windows_subtitles::Subtitles;
use super::{VideoFrame, VideoLoad, media_error};
use crate::d3d11::VideoView;
use crate::event::{Event, MediaState};
use crate::media::failure;
use crate::media::remote::{Stream, is_remote};
use crate::system_dll::media_foundation::{
    MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateMFByteStreamOnStream, MFStartup,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
use windows::Win32::Foundation::{RECT, S_OK};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11ShaderResourceView,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_TEX2D_SRV,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R8_UNORM,
    DXGI_FORMAT_R8G8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::core::{BSTR, HSTRING, Interface, implement};
mod paused_seek;
mod player;
mod tracks;
use paused_seek::{FirstPicture, PausedSeeks, Then};
#[allow(unused_imports)]
pub(crate) use player::*;
use tracks::{engine_frame_rate, engine_tracks};

/// While playing, how often the engine is asked for a new picture. Well under
/// a 120 Hz display's frame, so a picture is shown on the vsync it is due.
const PLAYING_POLL: Duration = Duration::from_millis(4);
/// Off screen: how often a playing engine is stepped (no picture is copied).
const HIDDEN_POLL: Duration = Duration::from_millis(33);
/// After a load or a seek, a paused video still gets its first picture.
const SETTLE_POLL: Duration = Duration::from_millis(16);
const SETTLE_FOR: Duration = Duration::from_secs(2);
/// A seek still under way this long while playing reports `waiting` (the reader's threshold).
const SEEK_WAITING_AFTER: Duration = Duration::from_millis(150);

/// What the engine's callback thread hands the event loop.
struct Shared {
    events: Mutex<Vec<u32>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// A remote src opened through the app's download, off the event loop.
    stream: Mutex<Option<Result<Arc<Stream>, String>>>,
}

/// A remote src whose download is opening: what was asked of it meanwhile.
struct Opening {
    play: bool,
    seek: Option<f64>,
}

#[implement(IMFMediaEngineNotify)]
struct Notify {
    shared: Arc<Shared>,
}

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _param1: usize, _param2: u32) -> windows::core::Result<()> {
        if let Ok(mut events) = self.shared.events.lock() {
            events.push(event);
        }
        (self.shared.wake)();
        Ok(())
    }
}

/// The D3D11 device the engines decode with, behind one DXGI device manager.
struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    manager: IMFDXGIDeviceManager,
    token: u32,
    /// The renderer's own device: pictures are drawn from the texture, never read back.
    renderer: bool,
}

struct Surface {
    texture: ID3D11Texture2D,
    /// What the renderer samples (none when the picture is read back instead).
    view: Option<VideoView>,
    format: DXGI_FORMAT,
    staging: Option<ID3D11Texture2D>,
    width: u32,
    height: u32,
}

struct Player {
    engine: IMFMediaEngine,
    shared: Arc<Shared>,
    src: String,
    surface: Option<Surface>,
    generation: u64,
    size: (u32, u32),
    playing: bool,
    /// Poll for a picture until then, even paused (after a load or a seek).
    settle_until: Option<Instant>,
    /// Device pixels the picture covers on screen: pictures read back into memory
    /// are scaled to it by the GPU (never above the video's own size).
    display: Option<(u32, u32)>,
    /// The display size changed: copy the current picture again, even paused.
    redraw: bool,
    /// The last UI frame did not draw it: no picture is copied (nor read back)
    /// until it is on screen again.
    hidden: bool,
    /// Pictures stay in the decoder's NV12 for the renderer (converted while drawn);
    /// off when this GPU's video processor cannot write NV12 (then BGRA).
    nv12: bool,
    /// Paused by its own end: the engine's `pause` for it is not reported again.
    ended_pause: bool,
    /// `loadedmetadata` was reported, by this engine or the player it went on from (`Resume`).
    loaded: bool,
    /// `canplay` was reported, likewise.
    can_play: bool,
    /// At its end as the app heard it: `ended` is not reported again before a play or a seek.
    ended: bool,
    /// Going on from another player: what it raises on its way to where that one was.
    quiet: Quiet,
    /// The remote download is opening; the engine has no source yet.
    opening: Option<Opening>,
    /// The app's own download behind a remote source (`filename`).
    stream: Option<Arc<Stream>>,
    /// `waiting` was reported; playing again ends it with `canplay`.
    waiting: bool,
    /// When a seek was asked and its `seeked` has not come (`waiting` while playing past
    /// it), and its target: `currentTime` until then.
    seek_started: Option<(Instant, f64)>,
    /// A seek made while paused whose picture has not come.
    paused_seeks: PausedSeeks,
    /// The time of the engine's newest picture, when it told it and it is the one
    /// on screen (or copied once back on screen).
    shown: Option<f64>,
    /// The time of the engine's first picture: later than 0 when the video starts late.
    first_picture: FirstPicture,
    /// Frames per second of the video stream, when the file tells it.
    frame_rate: Option<f64>,
    /// The file's audio streams once known (`audioTracks`); ids are the engine's stream numbers.
    tracks: Vec<AudioTrack>,
    /// An audio track to play once the engine has opened the file.
    pending_track: Option<u32>,
    /// Whose numbers the app's `audioTracks` ids are: a reader's while this stands in for one
    /// whose list the app has, until the engine knows the streams (then its own).
    ids: TrackIds,
    /// The picture the player it went on from showed, until this one shows its own.
    resumed_picture: Option<f64>,
    /// The stream the app chose, in the reader's numbers, for the reader that goes on (`ids`).
    reader_track: Option<u32>,
    /// `audiotracks` is due once the engine knows the streams: the app chose one while it opened.
    announce_tracks: bool,
    /// Stands in for a reader that could not hand its pictures over as textures (a format, or
    /// a renderer device without video): the mix it played through, to be one again on the
    /// renderer's next device.
    reader_mix: Option<crate::media::OutputMix>,
}

/// Events an engine going on from another player raises on its way to where that one was:
/// the app heard them from it, so each is dropped once.
#[derive(Default)]
struct Quiet {
    can_play: bool,
    seeked: bool,
}

/// A load that waits until the renderer is known (it picks the decoding path).
struct PendingLoad {
    src: String,
    looped: bool,
    muted: bool,
    volume: f32,
    mixer: Option<crate::media::OutputMix>,
    play: bool,
    seek: Option<f64>,
    /// The video goes on from where another player left it (a device change).
    resume: Option<Resume>,
}

impl PendingLoad {
    /// What the new player is told once made: what the app asked meanwhile. A video going on
    /// from where it was already plays, or stays paused, as it did.
    fn catch_up(&self) -> Vec<(&'static str, Option<f64>)> {
        let mut commands = Vec::new();
        if let Some(time) = self.seek {
            commands.push(("seek", Some(time)));
        }
        if self.play != self.resume.is_some_and(|resume| resume.playing) {
            commands.push((if self.play { "play" } else { "pause" }, None));
        }
        commands
    }
}

pub(crate) struct Videos {
    wake: Arc<dyn Fn() + Send + Sync>,
    /// D3D11 renderer: decoder textures drawn directly (Source Reader).
    readers: HashMap<String, ReaderPlayer>,
    /// Loads made before the renderer was known.
    pending_loads: HashMap<String, PendingLoad>,
    /// `playbackRate` of each video not at 1, applied to the player it gets.
    rates: HashMap<String, f64>,
    /// Each video's embedded text subtitles, read by a thread of their own.
    subtitles: HashMap<String, Subtitles>,
    renderer_known: bool,
    factory: Option<IMFMediaEngineClassFactory>,
    gpu: Option<Gpu>,
    /// The renderer's D3D11 device, when it has one.
    renderer_device: Option<ID3D11Device>,
    players: HashMap<String, Player>,
    changed: Vec<(String, Option<VideoFrame>)>,
    /// Events raised outside `tick` (a failed device switch), sent with the next one.
    pending: Vec<Event>,
    /// Videos failed with the renderer's device lost under them: why (`take_device_loss`).
    device_loss: Option<String>,
    /// Videos whose new picture must go through a UI paint (a parked video's copy:
    /// the last frame's commands still hold the decoder's texture).
    repaint: Vec<String>,
}

fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

/// A local path as the URL Media Foundation's source resolver expects.
fn source_url(src: &str) -> String {
    if src.contains("://") {
        return src.to_string();
    }
    let path = std::path::absolute(src).unwrap_or_else(|_| src.into());
    let path = path.to_string_lossy().replace('\\', "/");
    let encoded: String = path
        .chars()
        .map(|c| match c {
            ' ' => "%20".to_string(),
            '#' => "%23".to_string(),
            '%' => "%25".to_string(),
            '?' => "%3F".to_string(),
            c => c.to_string(),
        })
        .collect();
    format!("file:///{}", encoded.trim_start_matches('/'))
}

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let (device, context) = crate::system_dll::create_d3d11_device(
        D3D_DRIVER_TYPE_HARDWARE,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        None,
    )?
    .map_err(win)?;
    Ok((
        device.ok_or("D3D11 device was not created")?,
        context.ok_or("D3D11 context was not created")?,
    ))
}

/// Media Foundation decodes on its own threads with the device the app also uses.
fn protect(device: &ID3D11Device) {
    if let Ok(multithread) = device.cast::<ID3D11Multithread>() {
        unsafe {
            let _ = multithread.SetMultithreadProtected(true);
        }
    }
}

fn same(a: &ID3D11Device, b: &ID3D11Device) -> bool {
    a.as_raw() == b.as_raw()
}

impl Videos {
    pub(crate) fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            wake: Arc::new(wake),
            factory: None,
            gpu: None,
            renderer_device: None,
            players: HashMap::new(),
            changed: Vec::new(),
            pending: Vec::new(),
            device_loss: None,
            repaint: Vec::new(),
            readers: HashMap::new(),
            pending_loads: HashMap::new(),
            rates: HashMap::new(),
            subtitles: HashMap::new(),
            renderer_known: false,
        }
    }

    pub(crate) fn handles(&self, id: &str) -> bool {
        self.players.contains_key(id)
            || self.readers.contains_key(id)
            || self.pending_loads.contains_key(id)
    }

    /// The renderer's D3D11 device (`None` for the CPU and wgpu renderers). Engines
    /// move to it, or off it, the next time they decode.
    pub(crate) fn attach_renderer(&mut self, device: Option<ID3D11Device>) {
        let unchanged = match (&self.renderer_device, &device) {
            (Some(a), Some(b)) => same(a, b),
            (None, None) => true,
            _ => false,
        };
        let first = !self.renderer_known;
        self.renderer_known = true;
        if unchanged {
            if first {
                self.start_pending();
            }
            return;
        }
        self.renderer_device = device;
        // Readers decode onto the renderer's device: a new device (or none) loads them again where they were.
        self.load_again_on_renderer();
        if self.gpu.is_some()
            && let Err(message) = self.switch_device()
        {
            for (id, player) in self.players.drain() {
                self.changed.push((id.clone(), None));
                self.pending
                    .push(media_error(&id, failure(&player.src, &message)));
            }
        }
        self.start_pending();
    }

    /// The renderer's device was lost (a driver reset): the videos decoding on it, and loads
    /// made meanwhile, wait for its next one (`attach_renderer`).
    pub(crate) fn lose_renderer(&mut self) {
        self.renderer_known = false;
        self.load_again_on_renderer();
    }

    /// Why videos decoding on the renderer's device failed, when it was lost under them (a
    /// driver reset): the renderer must make a new one for them to go on.
    pub(crate) fn take_device_loss(&mut self) -> Option<String> {
        self.device_loss.take()
    }

    /// Readers, and the engines standing in for one, load again where they were once
    /// `start_pending` runs: as a reader first, whatever device the last one was made on.
    fn load_again_on_renderer(&mut self) {
        let readers: Vec<(String, ReaderPlayer)> = self.readers.drain().collect();
        for (id, reader) in readers {
            self.load_again(id, reader_load(&reader));
        }
        let stand_ins: Vec<String> = self
            .players
            .iter()
            .filter(|(_, player)| player.reader_mix.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        for id in stand_ins {
            if let Some(player) = self.players.remove(&id) {
                self.load_again(id, engine_load(&player));
            }
        }
    }

    /// Video `id` loads again as `load` says once `start_pending` runs; its picture goes meanwhile.
    fn load_again(&mut self, id: String, load: PendingLoad) {
        self.changed.push((id.clone(), None));
        self.pending_loads.insert(id, load);
    }

    /// Loads that waited for the renderer: now it is known, each takes its path.
    fn start_pending(&mut self) {
        let pending: Vec<(String, PendingLoad)> = self.pending_loads.drain().collect();
        for (id, load) in pending {
            let events = self.create(&id, &load);
            self.pending.extend(events);
            for (action, time) in load.catch_up() {
                let events = self.command(&id, action, time, None, None, None);
                self.pending.extend(events);
            }
        }
    }

    /// Points the device manager (and so every engine) at the device pictures should land on.
    fn switch_device(&mut self) -> Result<(), String> {
        let Some(gpu) = self.gpu.as_mut() else {
            return Ok(());
        };
        let (device, context, renderer) = match &self.renderer_device {
            Some(device) => {
                let context = unsafe { device.GetImmediateContext() }.map_err(win)?;
                (device.clone(), context, true)
            }
            None => {
                let (device, context) = create_device()?;
                (device, context, false)
            }
        };
        protect(&device);
        unsafe { gpu.manager.ResetDevice(&device, gpu.token) }.map_err(win)?;
        gpu.device = device;
        gpu.context = context;
        gpu.renderer = renderer;
        for player in self.players.values_mut() {
            player.surface = None;
            player.settle_until = Some(Instant::now() + SETTLE_FOR);
        }
        Ok(())
    }

    /// The Media Engine (CPU and wgpu renderers only): the Source Reader path never loads it.
    fn ensure_engine_factory(&mut self) -> Result<(), String> {
        self.ensure_gpu()?;
        if self.factory.is_none() {
            self.factory = Some(
                unsafe {
                    CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)
                }
                .map_err(win)?,
            );
        }
        Ok(())
    }

    /// Media Foundation and the device manager decoders share.
    fn ensure_gpu(&mut self) -> Result<(), String> {
        if self.gpu.is_none() {
            crate::system_dll::media_foundation_present()?;
            unsafe {
                // The event loop's thread; already initialized by the window in practice.
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(win)?;
            }
            let (device, context, renderer) = match &self.renderer_device {
                Some(device) => (
                    device.clone(),
                    unsafe { device.GetImmediateContext() }.map_err(win)?,
                    true,
                ),
                None => {
                    let (device, context) = create_device()?;
                    (device, context, false)
                }
            };
            protect(&device);
            let mut token = 0_u32;
            let mut manager = None;
            unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager) }.map_err(win)?;
            let manager = manager.ok_or("DXGI device manager was not created")?;
            unsafe { manager.ResetDevice(&device, token) }.map_err(win)?;
            self.gpu = Some(Gpu {
                device,
                context,
                manager,
                token,
                renderer,
            });
        }
        Ok(())
    }

    fn create_player(
        &mut self,
        load: &VideoLoad<'_>,
        resume: Option<&Resume>,
    ) -> Result<Player, String> {
        self.ensure_engine_factory()?;
        let shared = Arc::new(Shared {
            events: Mutex::new(Vec::new()),
            wake: self.wake.clone(),
            stream: Mutex::new(None),
        });
        let notify: IMFMediaEngineNotify = Notify {
            shared: shared.clone(),
        }
        .into();
        let gpu = self.gpu.as_ref().unwrap();
        let engine = unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 3).map_err(win)?;
            let attributes = attributes.ok_or("media attributes were not created")?;
            attributes
                .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)
                .map_err(win)?;
            attributes
                .SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &gpu.manager)
                .map_err(win)?;
            attributes
                .SetUINT32(
                    &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                    DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                )
                .map_err(win)?;
            self.factory
                .as_ref()
                .unwrap()
                .CreateInstance(0, &attributes)
                .map_err(win)?
        };
        unsafe {
            engine.SetLoop(load.looped).map_err(win)?;
            engine.SetMuted(load.muted).map_err(win)?;
            engine
                .SetVolume(f64::from(load.volume.clamp(0.0, 1.0)))
                .map_err(win)?;
            engine
                .SetPreload(MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC)
                .map_err(win)?;
        }
        // A remote file goes through the app's own download (as on the reader
        // path): a refused or unknown host fails at once, the moov box at the end
        // is one range request, and a short file stays whole for loops and seeks.
        let opening = if is_remote(load.src) && streamable(load.src) {
            let (url, shared) = (load.src.to_string(), shared.clone());
            std::thread::Builder::new()
                .name("tarve-video-open".into())
                .spawn(move || {
                    let opened = Stream::open_windowed(&url, VIDEO_WINDOW);
                    *shared.stream.lock().unwrap_or_else(|p| p.into_inner()) = Some(opened);
                    (shared.wake)();
                })
                .map_err(|error| error.to_string())?;
            Some(Opening {
                play: false,
                seek: None,
            })
        } else {
            unsafe { engine.SetSource(&BSTR::from(source_url(load.src))) }.map_err(win)?;
            None
        };
        let mut player = Player {
            engine,
            shared,
            src: load.src.to_string(),
            surface: None,
            generation: 0,
            size: (0, 0),
            playing: false,
            settle_until: Some(Instant::now() + SETTLE_FOR),
            display: None,
            redraw: false,
            hidden: false,
            nv12: true,
            ended_pause: false,
            loaded: false,
            can_play: false,
            ended: false,
            quiet: Quiet::default(),
            opening,
            stream: None,
            waiting: false,
            seek_started: None,
            paused_seeks: PausedSeeks::default(),
            shown: None,
            first_picture: FirstPicture::default(),
            frame_rate: None,
            tracks: Vec::new(),
            pending_track: None,
            ids: TrackIds::Engine,
            resumed_picture: None,
            reader_track: None,
            announce_tracks: false,
            reader_mix: None,
        };
        if let Some(resume) = resume {
            player.go_on(resume).map_err(win)?;
        }
        Ok(player)
    }

    pub(crate) fn load(
        &mut self,
        id: &str,
        load: VideoLoad<'_>,
        mixer: Option<crate::media::OutputMix>,
    ) -> Vec<Event> {
        let removed = self.players.remove(id).is_some() | self.readers.remove(id).is_some();
        self.pending_loads.remove(id);
        self.subtitles.insert(
            id.to_string(),
            Subtitles::spawn(load.src, self.wake.clone()),
        );
        // A new source starts at the normal rate, as HTMLMediaElement.load() does.
        self.rates.remove(id);
        if removed {
            self.changed.push((id.to_string(), None));
        }
        let load = PendingLoad {
            src: load.src.to_string(),
            looped: load.looped,
            muted: load.muted,
            volume: load.volume,
            mixer,
            play: false,
            seek: None,
            resume: None,
        };
        if !self.renderer_known {
            self.pending_loads.insert(id.to_string(), load);
            return Vec::new();
        }
        self.create(id, &load)
    }

    /// The D3D11 renderer reads decoder textures directly; the others take the
    /// Media Engine's pictures (read back into memory).
    fn create(&mut self, id: &str, load: &PendingLoad) -> Vec<Event> {
        let result = match (self.renderer_device.clone(), &load.mixer) {
            (Some(device), Some(mixer)) => self.ensure_gpu().and_then(|()| {
                let gpu = self.gpu.as_ref().ok_or("no video device")?;
                ReaderPlayer::new(
                    source_url(&load.src),
                    &load.src,
                    &gpu.manager,
                    device,
                    mixer.clone(),
                    load.looped,
                    load.muted,
                    load.volume,
                    load.resume,
                    self.wake.clone(),
                )
                .map(|reader| {
                    self.readers.insert(id.to_string(), reader);
                })
            }),
            _ => self
                .create_player(
                    &VideoLoad {
                        src: &load.src,
                        looped: load.looped,
                        muted: load.muted,
                        volume: load.volume,
                    },
                    load.resume.as_ref(),
                )
                .map(|player| {
                    self.players.insert(id.to_string(), player);
                }),
        };
        match result {
            Ok(()) => self.apply_rate(id),
            Err(message) => vec![media_error(id, failure(&load.src, message))],
        }
    }

    /// `textTracks[index].mode = "showing"` (`None`: no subtitles): cues of that embedded
    /// track come as `cuechange` events.
    pub(crate) fn set_text_track(&mut self, id: &str, index: Option<u32>) -> Vec<Event> {
        let Some(subtitles) = self.subtitles.get_mut(id) else {
            return vec![media_error(id, "media not loaded")];
        };
        match subtitles.select(index) {
            Ok(()) => Vec::new(),
            Err(message) => vec![media_error(id, message)],
        }
    }

    /// `audioTracks[index].enabled = true`: that stream plays alone, on either path.
    pub(crate) fn set_audio_track(&mut self, id: &str, index: u32) -> Vec<Event> {
        if let Some(reader) = self.readers.get_mut(id) {
            return match reader.set_audio_track(index) {
                Ok(true) => vec![reader_tracks_event(id, reader, &reader.audio_tracks())],
                Ok(false) => Vec::new(),
                Err(message) => vec![media_error(id, message)],
            };
        }
        // Loading again where it was: the player made next plays it.
        if let Some(resume) = self
            .pending_loads
            .get_mut(id)
            .and_then(|load| load.resume.as_mut())
        {
            resume.track = Some(index);
            resume.announce = true;
            return Vec::new();
        }
        let Some(player) = self.players.get_mut(id) else {
            return vec![media_error(id, "media not loaded")];
        };
        if player.ids == TrackIds::Reader {
            // Standing in for a reader with the reader's ids: it plays the stream once back.
            player.reader_track = Some(index);
            player.announce_tracks = true;
            return Vec::new();
        }
        if player.tracks.is_empty() {
            player.pending_track = Some(index);
            player.announce_tracks |= player.loaded;
            return Vec::new();
        }
        match player.select_audio(index) {
            Ok(()) => vec![player.tracks_event(id)],
            Err(message) => vec![media_error(id, message)],
        }
    }

    /// `playbackRate`: the sound keeps its pitch; pictures follow.
    pub(crate) fn set_rate(&mut self, id: &str, rate: f64) -> Vec<Event> {
        let rate = rate.clamp(0.0625, 16.0);
        if (rate - 1.0).abs() < 1e-9 {
            self.rates.remove(id);
        } else {
            self.rates.insert(id.to_string(), rate);
        }
        if let Some(reader) = self.readers.get_mut(id) {
            reader.set_rate(rate);
            return Vec::new();
        }
        if self.players.contains_key(id) {
            return self.apply_rate(id);
        }
        Vec::new()
    }

    /// Gives the player of `id` its rate (the Media Engine keeps the default across a source set later).
    fn apply_rate(&mut self, id: &str) -> Vec<Event> {
        let rate = self.rates.get(id).copied().unwrap_or(1.0);
        if let Some(reader) = self.readers.get_mut(id) {
            reader.set_rate(rate);
        }
        let Some(player) = self.players.get(id) else {
            return Vec::new();
        };
        let result = unsafe {
            player
                .engine
                .SetDefaultPlaybackRate(rate)
                .and_then(|()| player.engine.SetPlaybackRate(rate))
        };
        match result {
            Ok(()) => Vec::new(),
            Err(error) => vec![media_error(id, failure(&player.src, win(error)))],
        }
    }

    /// A video the Source Reader cannot hand over as NV12 textures (VP8, or a renderer
    /// device without video): the Media Engine plays it instead, from where the reader was.
    fn engine_instead(&mut self, id: &str, reader: &ReaderPlayer) -> Option<Event> {
        let load = VideoLoad {
            src: &reader.src,
            looped: reader.looped(),
            muted: reader.muted(),
            volume: reader.volume(),
        };
        match self.create_player(&load, Some(&reader.resume())) {
            Ok(mut player) => {
                player.reader_mix = Some(reader.mixer());
                self.players.insert(id.to_string(), player);
                None
            }
            Err(message) => Some(media_error(id, failure(&reader.src, message))),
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
            self.pending_loads.remove(id);
            self.rates.remove(id);
            self.subtitles.remove(id);
            if self.players.remove(id).is_some() | self.readers.remove(id).is_some() {
                self.changed.push((id.to_string(), None));
            }
            return Vec::new();
        }
        if let Some(load) = self.pending_loads.get_mut(id) {
            match action {
                "play" => load.play = true,
                "pause" => load.play = false,
                "seek" => load.seek = time,
                "set" => {
                    load.looped = looped.unwrap_or(load.looped);
                    load.muted = muted.unwrap_or(load.muted);
                    load.volume = volume.map_or(load.volume, |v| v as f32);
                }
                _ => {}
            }
            return Vec::new();
        }
        if let Some(reader) = self.readers.get_mut(id) {
            let event = match action {
                "play" => reader.play().then_some("play"),
                "pause" => reader.pause().then_some("pause"),
                "seek" => {
                    reader.seek_to(time.unwrap_or(0.0), true);
                    Some("seeking")
                }
                "set" => {
                    reader.set(looped, muted, volume);
                    None
                }
                _ => None,
            };
            return event
                .map(|name| vec![reader_event(id, reader, name)])
                .unwrap_or_default();
        }
        let Some(player) = self.players.get_mut(id) else {
            return vec![media_error(id, "media not loaded")];
        };
        // Ended, play() starts over as HTMLMediaElement's does: an engine that went on from an
        // ended player stands at its last picture, not ended itself, so it is taken there.
        let restart =
            action == "play" && player.ended && !unsafe { player.engine.IsEnded() }.as_bool();
        // The app's own play or seek: what follows is news to it.
        match action {
            "play" => player.ended = false,
            "seek" => {
                player.ended = false;
                player.quiet = Quiet::default();
            }
            _ => {}
        }
        if let Some(opening) = player.opening.as_mut() {
            match action {
                "play" => {
                    opening.play = true;
                    if restart {
                        opening.seek = Some(0.0);
                    }
                }
                "pause" => opening.play = false,
                "seek" => opening.seek = time,
                _ => {}
            }
            if action != "set" {
                return Vec::new();
            }
        }
        if restart {
            // Its `seeked` comes as the engine's own start over raises one.
            player.quiet.seeked = false;
            player.first_picture.sought(0.0);
            if let Err(error) = unsafe { player.engine.SetCurrentTime(0.0) } {
                return vec![media_error(id, failure(&player.src, win(error)))];
            }
        }
        let engine = &player.engine;
        let result = unsafe {
            match action {
                "play" => engine.Play(),
                "pause" => engine.Pause(),
                "seek" => player.seek(time.unwrap_or(0.0)),
                "set" => (|| {
                    if let Some(looped) = looped {
                        engine.SetLoop(looped)?;
                    }
                    if let Some(muted) = muted {
                        engine.SetMuted(muted)?;
                    }
                    if let Some(volume) = volume {
                        engine.SetVolume(volume.clamp(0.0, 1.0))?;
                    }
                    Ok(())
                })(),
                _ => Ok(()),
            }
        };
        match result {
            // `seeking` at once, as HTMLMediaElement fires it when the seek starts.
            Ok(()) if action == "seek" => vec![player.event(id, "seeking")],
            Ok(()) => Vec::new(),
            Err(error) => vec![media_error(id, failure(&player.src, win(error)))],
        }
    }

    /// Engine events become media events; due pictures are drawn.
    pub(crate) fn tick(&mut self, now: Instant) -> Vec<Event> {
        let mut out = std::mem::take(&mut self.pending);
        if self.players.is_empty() && self.readers.is_empty() {
            return out;
        }
        let gpu = self.gpu.as_ref();
        let mut lost = Vec::new();
        for (id, player) in &mut self.players {
            let opened = player.opening.as_ref().and_then(|_| {
                player
                    .shared
                    .stream
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
            });
            if let Some(opened) = opened
                && let Err(message) = opened.and_then(|stream| player.open_stream(stream))
            {
                out.push(media_error(id, failure(&player.src, message)));
            }
            let events = std::mem::take(
                &mut *player
                    .shared
                    .events
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()),
            );
            for event in events {
                let event = MF_MEDIA_ENGINE_EVENT(event as i32);
                let name = match event {
                    MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA | MF_MEDIA_ENGINE_EVENT_FORMATCHANGE => {
                        player.size = player.size();
                        player.frame_rate = engine_frame_rate(&player.engine);
                        let mut name = None;
                        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA {
                            // Heard from the player it went on from: neither is sent again.
                            let heard = std::mem::replace(&mut player.loaded, true);
                            player.tracks = engine_tracks(&player.engine);
                            // Standing in for a reader whose list the app has: no stream
                            // matches the reader's ids exactly, so the app gets this one's
                            // list (its default playing) and chooses by these ids from now on.
                            if player.ids == TrackIds::Reader {
                                player.ids = TrackIds::Engine;
                                player.reader_track = None;
                                player.announce_tracks = true;
                            }
                            if let Some(index) = player.pending_track.take()
                                && let Err(message) = player.select_audio(index)
                            {
                                out.push(media_error(id, message));
                            }
                            let announce = std::mem::take(&mut player.announce_tracks);
                            if (!heard || announce) && !player.tracks.is_empty() {
                                out.push(player.tracks_event(id));
                            }
                            name = (!heard).then_some("loadedmetadata");
                        }
                        player.settle_until = Some(now + SETTLE_FOR);
                        name
                    }
                    // Only from paused, as `play` is fired: not for one going on from a player that played.
                    MF_MEDIA_ENGINE_EVENT_PLAY => {
                        (!std::mem::replace(&mut player.playing, true)).then_some("play")
                    }
                    MF_MEDIA_ENGINE_EVENT_PAUSE => {
                        player.playing = false;
                        (!std::mem::take(&mut player.ended_pause)).then_some("pause")
                    }
                    MF_MEDIA_ENGINE_EVENT_SEEKED => {
                        player.settle_until = Some(now + SETTLE_FOR);
                        let seeked = player.seeked(now);
                        if !std::mem::take(&mut player.quiet.seeked) {
                            seeked_events(id, player, seeked, &mut out);
                        }
                        None
                    }
                    MF_MEDIA_ENGINE_EVENT_TIMEUPDATE => Some("timeupdate"),
                    MF_MEDIA_ENGINE_EVENT_ENDED => {
                        player.playing = false;
                        // The Media Engine stays unpaused at the end, so a later play()
                        // fired no `play` and its clock ran past the duration. Paused, as
                        // a browser's element is: play() starts over and ends again.
                        if !unsafe { player.engine.IsPaused() }.as_bool() {
                            player.ended_pause = unsafe { player.engine.Pause() }.is_ok();
                        }
                        (!std::mem::replace(&mut player.ended, true)).then_some("ended")
                    }
                    MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY => {
                        player.settle_until = Some(now + SETTLE_FOR);
                        None
                    }
                    MF_MEDIA_ENGINE_EVENT_CANPLAY => {
                        player.settle_until = Some(now + SETTLE_FOR);
                        player.can_play = true;
                        (!std::mem::take(&mut player.quiet.can_play)).then_some("canplay")
                    }
                    // Not while it first opens: `loadedmetadata` and `canplay` tell that.
                    MF_MEDIA_ENGINE_EVENT_WAITING if player.size != (0, 0) && !player.waiting => {
                        player.waiting = true;
                        Some("waiting")
                    }
                    // Playing again after `waiting`: browsers fire `playing`; `canplay` ends the wait here.
                    MF_MEDIA_ENGINE_EVENT_PLAYING => {
                        std::mem::take(&mut player.waiting).then_some("canplay")
                    }
                    MF_MEDIA_ENGINE_EVENT_PROGRESS => Some("progress"),
                    MF_MEDIA_ENGINE_EVENT_ERROR => {
                        let removed = gpu
                            .filter(|gpu| gpu.renderer)
                            .and_then(|gpu| unsafe { gpu.device.GetDeviceRemovedReason() }.err());
                        match removed {
                            // Failed with the renderer's device (a driver reset): it loads again
                            // where it was on the one made next.
                            Some(reason) => {
                                self.device_loss = Some(format!(
                                    "{}; device removal reason: {reason}",
                                    player.error_message()
                                ));
                                lost.push(id.clone());
                            }
                            None => out.push(media_error(id, player.error_message())),
                        }
                        None
                    }
                    _ => None,
                };
                if let Some(name) = name {
                    out.push(player.event(id, name));
                }
            }
            // The engine reports no `waiting` while a seek downloads its target: as a
            // browser, a seek still under way while playing is a wait.
            if player.playing
                && !player.waiting
                && player
                    .seek_started
                    .is_some_and(|(started, _)| now.duration_since(started) >= SEEK_WAITING_AFTER)
            {
                player.waiting = true;
                out.push(player.event(id, "waiting"));
            }
        }
        for id in lost {
            if let Some(player) = self.players.remove(&id) {
                self.load_again(id, engine_load(&player));
            }
        }
        // Embedded subtitles: the track list once known, then the cue under the current time.
        for (id, subtitles) in &mut self.subtitles {
            let base = if let Some(reader) = self.readers.get(id) {
                Some((reader.time(), reader_state(id, reader, "texttracks")))
            } else {
                self.players
                    .get(id)
                    .map(|player| (player.current_time(), player.state(id, "texttracks")))
            };
            let Some((time, base)) = base else { continue };
            for change in subtitles.tick(time) {
                out.push(change.event(base.clone()));
            }
        }
        let mut failed = Vec::new();
        for (id, reader) in &mut self.readers {
            match reader.tick(now) {
                Ok((events, changed)) => {
                    for name in events {
                        out.push(if name == "audiotracks" {
                            reader_tracks_event(id, reader, &reader.audio_tracks())
                        } else {
                            reader_event(id, reader, name)
                        });
                        if name == "loadedmetadata" {
                            let tracks = reader.audio_tracks();
                            if !tracks.is_empty() {
                                out.push(reader_tracks_event(id, reader, &tracks));
                            }
                        }
                    }
                    if changed {
                        if reader.parked() {
                            self.repaint.push(id.clone());
                        }
                        let (width, height) = reader.size();
                        self.changed.push((
                            id.clone(),
                            Some(VideoFrame {
                                width,
                                height,
                                generation: reader.generation,
                                pixels: None,
                            }),
                        ));
                    }
                }
                Err(message) => failed.push((id.clone(), failure(&reader.src, message))),
            }
        }
        // Readers decode on the renderer's device: a driver reset fails them with it, and they
        // load again where they were on the device made next.
        let removed = self
            .renderer_device
            .as_ref()
            .and_then(|device| unsafe { device.GetDeviceRemovedReason() }.err());
        for (id, message) in failed {
            let reader = self.readers.remove(&id);
            if let (Some(reason), Some(reader)) = (&removed, &reader) {
                self.load_again(id, reader_load(reader));
                self.device_loss = Some(format!("{message}; device removal reason: {reason}"));
                continue;
            }
            self.changed.push((id.clone(), None));
            match reader.filter(ReaderPlayer::unsupported) {
                Some(reader) => {
                    out.extend(self.engine_instead(&id, &reader));
                    out.extend(self.apply_rate(&id));
                }
                None => out.push(media_error(&id, message)),
            }
        }
        let Some(gpu) = self.gpu.as_ref() else {
            return out;
        };
        for (id, player) in &mut self.players {
            let settling = player.settle_until.is_some_and(|until| until > now);
            // Again only once there is a picture to copy.
            let again = std::mem::take(&mut player.redraw) && player.generation > 0;
            if !player.playing && !settling && !again {
                player.settle_until = None;
            } else {
                match player.transfer(gpu, again) {
                    Ok(Some(frame)) => {
                        if !player.playing {
                            // The paused picture arrived: stop polling for it.
                            player.settle_until = None;
                        }
                        self.changed.push((id.clone(), Some(frame)));
                    }
                    Ok(None) => {}
                    Err(message) => match unsafe { gpu.device.GetDeviceRemovedReason() } {
                        // Lost with the renderer's device: on the one made next, it goes on.
                        Err(reason) if gpu.renderer => {
                            self.device_loss =
                                Some(format!("{message}; device removal reason: {reason}"));
                        }
                        _ => out.push(media_error(id, failure(&player.src, message))),
                    },
                }
            }
            let seeked = player.tick_paused_seek(now);
            seeked_events(id, player, seeked, &mut out);
        }
        out
    }

    /// Device pixels each video covered in the last paint: pictures are copied at
    /// that size; a paused one is copied again when it changes.
    pub(crate) fn set_display_sizes(&mut self, sizes: impl Fn(&str) -> Option<(u32, u32)>) {
        for (id, player) in &mut self.players {
            let size = sizes(id);
            if size != player.display {
                player.display = size;
                player.redraw = !player.playing;
            }
        }
    }

    /// Which videos the last UI frame drew: the ones off screen stop decoding
    /// pictures after a while (see `ReaderPlayer::set_visible`).
    pub(crate) fn set_visible(&mut self, visible: impl Fn(&str) -> bool) {
        let now = Instant::now();
        for (id, reader) in &mut self.readers {
            reader.set_visible(visible(id), now);
        }
        for (id, player) in &mut self.players {
            let shown = visible(id);
            if player.hidden && shown {
                // Back on screen: the current picture at once, even paused.
                player.redraw = true;
            }
            player.hidden = !shown;
        }
    }

    /// Videos whose last picture must be painted, not just presented (see `repaint`).
    pub(crate) fn take_repaint(&mut self) -> Vec<String> {
        std::mem::take(&mut self.repaint)
    }

    /// Pictures that changed (`None`: the video went away) since the last call.
    pub(crate) fn take_frames(&mut self) -> Vec<(String, Option<VideoFrame>)> {
        std::mem::take(&mut self.changed)
    }

    /// The current picture of video `id` (a reader's decoder texture).
    pub(crate) fn view(&self, id: &str) -> Option<VideoView> {
        self.readers.get(id).and_then(|reader| reader.view_now())
    }

    /// Texture views of the current pictures, for the D3D11 renderer to sample.
    pub(crate) fn views(&self) -> Vec<(String, VideoView)> {
        self.players
            .iter()
            .filter_map(|(id, player)| {
                let view = player.surface.as_ref()?.view.clone()?;
                Some((id.clone(), view))
            })
            .chain(
                self.readers
                    .iter()
                    .filter_map(|(id, reader)| Some((id.clone(), reader.view_now()?))),
            )
            .collect()
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        // Readers wake at their next picture's time, not on a fixed poll.
        let reading = self
            .readers
            .values()
            .filter_map(|reader| reader.due(now))
            .min();
        self.players
            .values()
            .filter_map(|player| {
                if player.playing && player.hidden && player.generation > 0 {
                    // Off screen: the engine only needs stepping through its pictures.
                    Some(now + HIDDEN_POLL)
                } else if player.playing {
                    Some(now + PLAYING_POLL)
                } else {
                    player
                        .settle_until
                        .filter(|until| *until > now)
                        .map(|_| now + SETTLE_POLL)
                }
            })
            .chain(reading)
            .min()
    }
}

/// A seek over for the app: `seeked`, and `canplay` when it had made the video wait.
fn seeked_events(
    id: &str,
    player: &mut Player,
    seeked: windows::core::Result<bool>,
    out: &mut Vec<Event>,
) {
    match seeked {
        Ok(true) => {
            out.push(player.event(id, "seeked"));
            if std::mem::take(&mut player.waiting) {
                out.push(player.event(id, "canplay"));
            }
        }
        Ok(false) => {}
        Err(error) => out.push(media_error(id, failure(&player.src, win(error)))),
    }
}

/// What loads `reader`'s video again where it is.
fn reader_load(reader: &ReaderPlayer) -> PendingLoad {
    let resume = reader.resume();
    PendingLoad {
        src: reader.src.clone(),
        looped: reader.looped(),
        muted: reader.muted(),
        volume: reader.volume(),
        mixer: Some(reader.mixer()),
        play: resume.playing,
        seek: None,
        resume: Some(resume),
    }
}

/// What loads an engine's video again where it is: as a reader first when it stands in for one.
fn engine_load(player: &Player) -> PendingLoad {
    let resume = player.resume();
    let engine = &player.engine;
    unsafe {
        PendingLoad {
            src: player.src.clone(),
            looped: engine.GetLoop().as_bool(),
            muted: engine.GetMuted().as_bool(),
            volume: engine.GetVolume() as f32,
            mixer: player.reader_mix.clone(),
            play: resume.playing,
            seek: None,
            resume: Some(resume),
        }
    }
}

fn reader_event(id: &str, reader: &ReaderPlayer, name: &str) -> Event {
    Event::Media(reader_state(id, reader, name))
}

/// `audiotracks` with the reader's audio `tracks`.
fn reader_tracks_event(id: &str, reader: &ReaderPlayer, tracks: &[AudioTrack]) -> Event {
    let mut state = reader_state(id, reader, "audiotracks");
    state.audio_tracks = Some(AudioTrack::json(tracks));
    Event::Media(state)
}

fn reader_state(id: &str, reader: &ReaderPlayer, name: &str) -> MediaState {
    let (width, height) = reader.size();
    let mut state = MediaState::new(id, name, reader.time(), reader.duration(), reader.paused());
    state.video_width = Some(width);
    state.video_height = Some(height);
    state.buffered = reader.buffered();
    if name == "loadedmetadata" {
        state.filename = Some(reader.filename());
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resume(playing: bool) -> Resume {
        Resume {
            time: 2.4,
            playing,
            ended: false,
            seeking: false,
            waiting: false,
            track: Some(1),
            ids: TrackIds::Reader,
            announce: false,
            picture: Some(2.4),
            metadata: true,
            can_play: true,
        }
    }

    fn load(play: bool, seek: Option<f64>, resume: Option<Resume>) -> PendingLoad {
        PendingLoad {
            src: "clip.mp4".into(),
            looped: false,
            muted: false,
            volume: 1.0,
            mixer: None,
            play,
            seek,
            resume,
        }
    }

    #[test]
    fn a_video_going_on_after_a_device_change_is_asked_nothing_again() {
        assert_eq!(load(true, None, Some(resume(true))).catch_up(), []);
        assert_eq!(load(false, None, Some(resume(false))).catch_up(), []);
    }

    #[test]
    fn what_the_app_asked_while_the_device_changed_is_carried_out() {
        assert_eq!(
            load(false, Some(1.0), Some(resume(true))).catch_up(),
            [("seek", Some(1.0)), ("pause", None)]
        );
        assert_eq!(
            load(true, None, Some(resume(false))).catch_up(),
            [("play", None)]
        );
        assert_eq!(load(true, None, None).catch_up(), [("play", None)]);
    }

    #[test]
    fn an_audio_track_chosen_while_the_device_changed_plays_on_the_next_player() {
        let mut videos = Videos::new(|| {});
        videos
            .pending_loads
            .insert("v".into(), load(true, None, Some(resume(true))));
        assert!(videos.set_audio_track("v", 0).is_empty());
        let resume = videos.pending_loads["v"].resume.unwrap();
        assert_eq!((resume.track, resume.announce), (Some(0), true));
    }

    #[test]
    fn without_media_foundation_a_video_fails_naming_the_media_feature_pack_and_the_app_goes_on() {
        crate::system_dll::MEDIA_FOUNDATION_MISSING.set(true);
        let mut videos = Videos::new(|| {});
        videos.attach_renderer(None);
        for id in ["a", "b"] {
            let load = VideoLoad {
                src: "clip.mp4",
                looped: false,
                muted: false,
                volume: 1.0,
            };
            let events = videos.load(id, load, None);
            let [Event::MediaError(error)] = events.as_slice() else {
                panic!("{events:?}");
            };
            assert_eq!((error.id.as_str(), error.code), (id, "format"));
            assert!(
                error.message.contains("Media Feature Pack"),
                "{}",
                error.message
            );
            assert!(
                error.message.contains("tarve-missing-mfplat.dll"),
                "{}",
                error.message
            );
        }
        crate::system_dll::MEDIA_FOUNDATION_MISSING.set(false);
    }
}
