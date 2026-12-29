//! What the app does with its window's content: focus, scroll, layout and selection reads, text
//! fields, pointer capture, drags out to other apps, animation frames, media, surfaces, canvases,
//! diagnostics (inspect, capture, stats, performance) and the development error overlay.
//! Differs from TSX: off Linux `SurfaceGl::make_current` gives false and `proc_address` `None`, where surface.ts's `gl` looks up native's `tarve_surface_gl_*` symbols, which only Linux builds export, and throws.
//! Differs from TSX: in an app that shows no image, `capture` writes only `.png` paths until `tarve::host::install_image_codecs()` links every image encoder, where TSX always links them all; the capture's error names that call.
use super::listeners::Subscription;
use super::request::Request;
use super::{AppHandle, Error, functions, methods, unexpected, with_state};
use crate::dom;
use crate::timers::Timer;
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tarve_native::host::{
    CanvasPayload, Command, DragData, DropEffect, Event, FocusNavigation, FramePhases, ImageSource,
    InspectSnapshot, LayoutBox, PixelFormat, ScrollEdge, ScrollX, SelectMode, SelectionDirection,
    Stats,
};

/// `focus`'s options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusOptions {
    pub prevent_scroll: bool,
}

/// How a screen reader speaks an announcement: `Assertive` interrupts what it says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Politeness {
    #[default]
    Polite,
    Assertive,
}

/// Where `scroll_to` puts a scroll area on one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollAxis {
    /// An offset (sideways: CSS `scrollLeft`, from the start edge).
    Offset(f64),
    Start,
    End,
}

/// `scroll_to`'s position: each axis left `None` keeps its offset.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollToOptions {
    pub x: Option<ScrollAxis>,
    pub y: Option<ScrollAxis>,
    pub smooth: bool,
}

/// Where `scroll_into_view` puts the node in each scroll area around it (CSS `block`/`inline`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollAlignment {
    Start,
    Center,
    End,
    Nearest,
}

/// `scroll_into_view`'s options: vertically `Start`, horizontally `Nearest` by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollIntoViewOptions {
    pub block: ScrollAlignment,
    pub inline: ScrollAlignment,
    pub smooth: bool,
}

impl Default for ScrollIntoViewOptions {
    fn default() -> Self {
        Self {
            block: ScrollAlignment::Start,
            inline: ScrollAlignment::Nearest,
            smooth: false,
        }
    }
}

/// The focused text field and its selection (UTF-8 offsets).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSelection {
    pub id: String,
    pub anchor: usize,
    pub focus: usize,
}

/// A field's selection as the DOM has it (UTF-16 offsets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSelectionRange {
    pub start: usize,
    pub end: usize,
    pub direction: SelectionDirection,
}

/// An edit the focused field does as its menu would (`cut`, `copy`, `paste`, `selectAll`,
/// `undo`, `redo`, `delete`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

impl EditAction {
    fn name(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Cut => "cut",
            Self::Copy => "copy",
            Self::Paste => "paste",
            Self::Delete => "delete",
            Self::SelectAll => "selectAll",
        }
    }
}

/// What a drag out to other apps carries.
#[derive(Clone, Debug, Default)]
pub struct DragOutData {
    pub text: Option<String>,
    pub urls: Vec<String>,
    pub paths: Vec<String>,
    /// Image bytes or pixels (no path: the data is what is dragged).
    pub image: Option<ImageSource>,
}

/// `start_drag`'s options: the picture under the pointer, and what the drag allows (default all).
#[derive(Clone, Debug, Default)]
pub struct DragOutOptions {
    pub drag_image: Option<ImageSource>,
    pub effects: Vec<DropEffect>,
}

/// How a drag out ended: the effect the target took (`None` when it refused or none took it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DragOutResult {
    pub effect: DropEffect,
    pub supported: bool,
    pub error: Option<String>,
}

/// A phase's samples: count and nearest-rank percentiles, ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PhaseSummary {
    pub count: usize,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

/// The app thread's update phases, over the last 600 turns once measuring started (the first
/// `stats`, `performance` or `on_performance`): handlers and posted work, then the commit
/// (compiling and sending what changed), and the whole turn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UpdateStats {
    pub handlers: PhaseSummary,
    pub commit: PhaseSummary,
    pub update: PhaseSummary,
}

/// `stats`: the app thread's phases and native's.
#[derive(Clone, Debug, PartialEq)]
pub struct AppStats {
    pub app: UpdateStats,
    pub native: Stats,
}

/// Requests that read native's state (`layout`, `text_selection`, a text field's selection):
/// count, how many native did not answer, and how long they took until answered (ms).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SyncRequestStats {
    pub count: u64,
    pub timed_out: u64,
    pub total_ms: f64,
    pub max_ms: f64,
}

/// Native events this window received since performance was first read, in total and by type.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventCounts {
    pub total: u64,
    pub by_type: BTreeMap<String, u64>,
}

/// One window's performance reading.
#[derive(Clone, Debug, PartialEq)]
pub struct AppPerformance {
    pub app: UpdateStats,
    /// Native frame phases; `None` where native measures none.
    pub native: Option<FramePhases>,
    pub events: EventCounts,
    pub sync_requests: SyncRequestStats,
}

/// Samples kept per phase, as native keeps them.
const CAPACITY: usize = 600;

/// A ring of recent durations (ms) with nearest-rank percentiles.
#[derive(Default)]
struct Samples {
    values: Vec<f64>,
    next: usize,
}

impl Samples {
    fn push(&mut self, ms: f64) {
        if self.values.len() < CAPACITY {
            self.values.push(ms);
        } else {
            self.values[self.next] = ms;
        }
        self.next = (self.next + 1) % CAPACITY;
    }

    fn summary(&self) -> PhaseSummary {
        let mut sorted = self.values.clone();
        sorted.sort_by(f64::total_cmp);
        let round = |ms: f64| (ms * 1000.0).round() / 1000.0;
        let at = |q: f64| {
            if sorted.is_empty() {
                return 0.0;
            }
            let rank = ((sorted.len() as f64 * q).ceil() as usize).clamp(1, sorted.len());
            round(sorted[rank - 1])
        };
        PhaseSummary {
            count: sorted.len(),
            p50: at(0.5),
            p95: at(0.95),
            p99: at(0.99),
            max: sorted.last().map_or(0.0, |ms| round(*ms)),
        }
    }

    fn reset(&mut self) {
        self.values.clear();
        self.next = 0;
    }
}

#[derive(Default)]
struct Measure {
    handlers: Samples,
    commit: Samples,
    update: Samples,
    events: EventCounts,
    sync: SyncRequestStats,
}

impl Measure {
    fn update_stats(&self) -> UpdateStats {
        UpdateStats {
            handlers: self.handlers.summary(),
            commit: self.commit.summary(),
            update: self.update.summary(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Content {
    /// When the first animation frame was asked for: frame callbacks get the time since.
    started: Option<Instant>,
    /// Measuring since the first reading.
    measure: Option<Measure>,
    /// `TarveFrames` handles of the live surfaces, by id.
    surfaces: FxHashMap<String, u64>,
}

thread_local! {
    /// Whether the turns are timed (a reading asked for them): one check per turn before.
    static MEASURING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A turn of the app thread starts (or its commit): when measured, now.
pub(crate) fn stats_start() -> Option<Instant> {
    MEASURING.with(std::cell::Cell::get).then(Instant::now)
}

/// A turn ended: its handlers ran from `turn` to `commit`, its commit from then to now.
pub(crate) fn stats_turn(turn: Option<Instant>, commit: Option<Instant>) {
    let (Some(turn), Some(commit)) = (turn, commit) else {
        return;
    };
    let now = Instant::now();
    with_state(|state| {
        if let Some(measure) = &mut state.content.measure {
            measure
                .handlers
                .push(commit.duration_since(turn).as_secs_f64() * 1000.0);
            measure
                .commit
                .push(now.duration_since(commit).as_secs_f64() * 1000.0);
            measure
                .update
                .push(now.duration_since(turn).as_secs_f64() * 1000.0);
        }
    });
}

fn start_measuring(state: &mut super::State) {
    if state.content.measure.is_none() {
        state.content.measure = Some(Measure::default());
        MEASURING.with(|measuring| measuring.set(true));
    }
}

/// The app's own reading of native's state took `elapsed` (`None`: no answer).
fn timed_read(started: Instant, answered: bool) {
    with_state(|state| {
        if let Some(measure) = &mut state.content.measure {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            measure.sync.count += 1;
            if !answered {
                measure.sync.timed_out += 1;
            }
            measure.sync.total_ms += ms;
            measure.sync.max_ms = measure.sync.max_ms.max(ms);
        }
    });
}

/// The window's content events: surfaces, and the counts performance reads (while measured).
pub(crate) fn observe(event: &Event, _window: Option<&Arc<str>>) {
    if !matches!(event, Event::Surface(_)) && !MEASURING.with(std::cell::Cell::get) {
        return;
    }
    with_state(|state| {
        let content = &mut state.content;
        if let Some(measure) = &mut content.measure {
            measure.events.total += 1;
            *measure
                .events
                .by_type
                .entry(event.kind().to_string())
                .or_default() += 1;
        }
        if let Event::Surface(surface) = event {
            match (surface.event, surface.handle_type, &surface.handle) {
                ("ready", Some("TarveFrames" | "TarveGL"), Some(handle)) => {
                    if let Ok(handle) = handle.parse::<u64>() {
                        content.surfaces.insert(surface.id.clone(), handle);
                    }
                }
                ("ready" | "destroyed", _, _) => {
                    content.surfaces.remove(&surface.id);
                }
                _ => {}
            }
        }
    });
}

/// `id` must name something.
fn id_of(id: &str, what: &str) -> Result<String, Error> {
    if id.is_empty() {
        return super::invalid(format!("{what} requires an id"));
    }
    Ok(id.to_string())
}

/// The scroll areas around node `id` of `window`, innermost first (its native ancestors of kind
/// `scroll`).
fn scroll_areas_around(window: Option<&str>, id: &str) -> Vec<String> {
    dom::with(|dom| {
        let mut areas = Vec::new();
        let Some(mut key) = dom.key_in(window, id) else {
            return areas;
        };
        while let Some(parent) = dom.get(key).and_then(|el| el.parent) {
            if dom
                .get(parent)
                .and_then(|el| el.compiled.as_ref())
                .is_some_and(|compiled| compiled.native == "scroll")
            {
                areas.push(dom.native_id(parent));
            }
            key = parent;
        }
        areas
    })
}

/// How far a box from `start` to `end` moves to sit `alignment` in a view from `view_start` to
/// `view_end` (CSS `scrollIntoView`).
fn align_delta(
    start: f64,
    end: f64,
    view_start: f64,
    view_end: f64,
    alignment: ScrollAlignment,
) -> f64 {
    match alignment {
        ScrollAlignment::Start => start - view_start,
        ScrollAlignment::End => end - view_end,
        ScrollAlignment::Center => (start + end) / 2.0 - (view_start + view_end) / 2.0,
        ScrollAlignment::Nearest => {
            if start < view_start && end - start <= view_end - view_start
                || end > view_end && end - start > view_end - view_start
            {
                start - view_start
            } else if end > view_end || start < view_start {
                end - view_end
            } else {
                0.0
            }
        }
    }
}

fn scroll_command(id: String, position: ScrollToOptions) -> Result<Command, Error> {
    let x = match position.x {
        None => None,
        Some(ScrollAxis::Start) => Some(ScrollX::Offset(0.0)),
        Some(ScrollAxis::End) => Some(ScrollX::Edge(ScrollEdge::End)),
        Some(ScrollAxis::Offset(x)) if x.is_nan() => {
            return super::invalid("scroll_to x must be a number");
        }
        Some(ScrollAxis::Offset(x)) if x == f64::INFINITY => Some(ScrollX::Edge(ScrollEdge::End)),
        Some(ScrollAxis::Offset(x)) => Some(ScrollX::Offset(x.max(-f64::MAX))),
    };
    let y = match position.y {
        None => None,
        Some(ScrollAxis::Start) => Some(0.0),
        Some(ScrollAxis::End) => Some(f64::MAX),
        Some(ScrollAxis::Offset(y)) if y.is_nan() => {
            return super::invalid("scroll_to y must be a number");
        }
        Some(ScrollAxis::Offset(y)) => Some(y.clamp(0.0, f64::MAX)),
    };
    Ok(Command::ScrollTo {
        id,
        x,
        y,
        smooth: position.smooth,
    })
}

/// A field's handle (`text_field`): its selection read and set, its text edited as the DOM's
/// `setRangeText` and `insertText` do.
#[derive(Clone, Debug)]
pub struct TextFieldHandle {
    id: String,
    app: AppHandle,
}

impl TextFieldHandle {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Its selection (UTF-16 offsets and direction); `None` when it has none.
    pub fn selection(&self) -> Request<Option<TextSelectionRange>> {
        let id = self.id.clone();
        let started = Instant::now();
        self.app.request(
            move |request_id| Command::Selection {
                request_id,
                id: Some(id),
            },
            move |event| match event {
                Event::Selection(answer) => {
                    timed_read(started, true);
                    Ok(answer
                        .start
                        .zip(answer.end)
                        .map(|(start, end)| TextSelectionRange {
                            start,
                            end,
                            direction: answer.direction.unwrap_or_default(),
                        }))
                }
                _ => unexpected("selection"),
            },
        )
    }

    pub fn set_selection_range(&self, start: usize, end: usize, direction: SelectionDirection) {
        self.app.send(Command::SetSelection {
            id: self.id.clone(),
            start,
            end,
            direction,
        });
    }

    /// Selects all its text.
    pub fn select(&self) {
        self.app.send(Command::SetSelection {
            id: self.id.clone(),
            start: 0,
            end: usize::MAX,
            direction: SelectionDirection::None,
        });
    }

    /// Replaces `start..end` (the selection when `None`) with `text`; `select_mode` places the
    /// selection after it.
    pub fn set_range_text(
        &self,
        text: &str,
        start: Option<usize>,
        end: Option<usize>,
        select_mode: SelectMode,
    ) {
        self.app.send(Command::ReplaceText {
            id: self.id.clone(),
            text: text.to_string(),
            start,
            end,
            select_mode,
        });
    }

    /// Types `text` over the selection, the caret after it.
    pub fn insert_text(&self, text: &str) {
        self.set_range_text(text, None, None, SelectMode::End);
    }
}

/// HTMLMediaElement's methods for an `<audio>`/`<video>` (`media`).
#[derive(Clone, Debug)]
pub struct MediaController {
    id: String,
    app: AppHandle,
}

impl MediaController {
    fn command(&self, action: &str, set: impl FnOnce(&mut MediaFields)) {
        let mut fields = MediaFields::default();
        set(&mut fields);
        self.app.send(Command::Media {
            id: self.id.clone(),
            action: action.into(),
            src: None,
            time: fields.time,
            volume: fields.volume,
            muted: fields.muted,
            looped: None,
            kind: None,
            rate: fields.rate,
            track: fields.track,
        });
    }

    pub fn play(&self) {
        self.command("play", |_| {});
    }

    pub fn pause(&self) {
        self.command("pause", |_| {});
    }

    /// `currentTime = seconds`.
    pub fn seek(&self, seconds: f64) {
        self.command("seek", |fields| fields.time = Some(seconds.max(0.0)));
    }

    pub fn set_volume(&self, volume: f64) {
        self.command("set", |fields| fields.volume = Some(volume.clamp(0.0, 1.0)));
    }

    pub fn set_muted(&self, muted: bool) {
        self.command("set", |fields| fields.muted = Some(muted));
    }

    /// `playbackRate` (0.0625–16; anything else is the normal rate): the sound keeps its pitch.
    pub fn set_playback_rate(&self, rate: f64) {
        let rate = if rate.is_finite() && rate > 0.0 {
            rate.clamp(0.0625, 16.0)
        } else {
            1.0
        };
        self.command("rate", |fields| fields.rate = Some(rate));
    }

    /// Plays audio stream `id` alone.
    pub fn set_audio_track(&self, id: u32) {
        self.command("audioTrack", |fields| fields.track = Some(id));
    }

    /// Shows subtitle stream `id` inside the file; `None` none.
    pub fn set_text_track(&self, id: Option<u32>) {
        self.command("textTrack", |fields| fields.track = id);
    }
}

#[derive(Default)]
struct MediaFields {
    time: Option<f64>,
    volume: Option<f64>,
    muted: Option<bool>,
    rate: Option<f64>,
    track: Option<u32>,
}

/// A `<surface>`'s producer side (`surface`): a swap chain to compose, or pictures to show.
#[derive(Clone, Debug)]
pub struct SurfaceController {
    id: String,
    app: AppHandle,
}

impl SurfaceController {
    /// Shows the composition `IDXGISwapChain*` (a pointer of this process).
    pub fn attach(&self, swap_chain: u64) {
        self.app.send(Command::Surface {
            id: self.id.clone(),
            action: "attach".into(),
            swap_chain: Some(swap_chain.to_string()),
        });
    }

    pub fn detach(&self) {
        self.app.send(Command::Surface {
            id: self.id.clone(),
            action: "detach".into(),
            swap_chain: None,
        });
    }

    /// `TarveFrames` surfaces: shows one picture, copied before it returns (`stride`: bytes per
    /// row). App thread only (it reads the surface's handle there); false once the surface is
    /// gone or before it is ready.
    pub fn present(
        &self,
        pixels: &[u8],
        width: u32,
        height: u32,
        stride: Option<usize>,
        format: PixelFormat,
    ) -> bool {
        let Some(handle) =
            with_state(|state| state.content.surfaces.get(&self.id).copied()).flatten()
        else {
            return false;
        };
        let stride = stride.unwrap_or(width as usize * 4);
        tarve_native::host::surface_present(handle, pixels, width, height, stride, format).is_ok()
    }

    /// The surface's `TarveFrames`/`TarveGL` handle once it is ready (for another thread's
    /// producer: `tarve::host::surface_present`).
    pub fn handle(&self) -> Option<u64> {
        with_state(|state| state.content.surfaces.get(&self.id).copied()).flatten()
    }

    /// `TarveGL` surfaces: OpenGL rendering on the calling thread. The producer's thread calls
    /// `make_current` before making its GL resources (libmpv: `mpv_render_context_create` with
    /// `proc_address` as `get_proc_address`), then per picture `begin` → render into the FBO →
    /// `end`. Never blocks: the newest finished picture shows. Linux (Vello) only.
    pub fn gl(&self) -> SurfaceGl {
        SurfaceGl {
            surface: self.clone(),
        }
    }
}

/// A frame `SurfaceGl::begin` bound: render all of `width`×`height` into `fbo`. Its first row is
/// the top (libmpv: `FLIP_Y` 0; a y-up GL scene flips its projection).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceGlFrame {
    pub fbo: u32,
    pub width: u32,
    pub height: u32,
}

/// `eglGetProcAddress` as libmpv's `get_proc_address` takes it (its `ctx` is ignored).
pub type GlGetProcAddress =
    extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char) -> *mut std::ffi::c_void;

/// A `TarveGL` surface's OpenGL side (`SurfaceController::gl`).
#[derive(Clone, Debug)]
pub struct SurfaceGl {
    surface: SurfaceController,
}

impl SurfaceGl {
    /// Makes Tarve's GL context current on this thread (any thread): false when none can be made.
    pub fn make_current(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            tarve_native::host::surface_gl_make_current().is_ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// `eglGetProcAddress` (libmpv's `get_proc_address`); `None` without GL.
    pub fn proc_address(&self) -> Option<GlGetProcAddress> {
        #[cfg(target_os = "linux")]
        {
            Some(tarve_native::host::surface_gl_get_proc_address_fn())
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// Binds an FBO over a free image of the surface: `None` when no image is free yet (try again
    /// in a few milliseconds), the surface is gone or not ready. App thread (it reads the
    /// surface's handle there), or `begin_handle` with `SurfaceController::handle` on another.
    pub fn begin(&self) -> Option<SurfaceGlFrame> {
        self.surface.handle().and_then(Self::begin_handle)
    }

    /// Hands the picture to the UI once the GPU has drawn it (returns at once): false when no
    /// picture was begun, the surface changed size meanwhile or is gone. App thread, as `begin`.
    pub fn end(&self) -> bool {
        self.surface.handle().is_some_and(Self::end_handle)
    }

    /// `begin` for surface `handle` (`SurfaceController::handle`), on any thread.
    pub fn begin_handle(handle: u64) -> Option<SurfaceGlFrame> {
        #[cfg(target_os = "linux")]
        {
            tarve_native::host::surface_gl_begin(handle)
                .ok()
                .map(|frame| SurfaceGlFrame {
                    fbo: frame.fbo,
                    width: frame.width,
                    height: frame.height,
                })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = handle;
            None
        }
    }

    /// `end` for surface `handle`, on any thread.
    pub fn end_handle(handle: u64) -> bool {
        #[cfg(target_os = "linux")]
        {
            tarve_native::host::surface_gl_end(handle).is_ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = handle;
            false
        }
    }
}

/// A `<canvas>` drawn into without rendering (`canvas`): a display list as native takes it, and
/// its pixels read back.
#[derive(Clone, Debug)]
pub struct CanvasController {
    id: String,
    app: AppHandle,
}

impl CanvasController {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn app(&self) -> &AppHandle {
        &self.app
    }

    /// The canvas's persistent 2D context, while it is mounted. As in HTML the canvas is a
    /// `width`×`height` bitmap that each call draws on once: the calls made in a frame go to it
    /// together, once the frame's callbacks ran, and nothing re-renders. The bitmap keeps what was
    /// drawn until `clear_rect` clears it; a canvas that draws nothing costs nothing. A new
    /// `width` or `height` on the element resizes the same context, empty and with its state
    /// reset; the canvas mounted again gets a new context. The first call's `settings` make it.
    /// App thread only.
    pub fn get_context(
        &self,
        settings: super::canvas::ContextSettings,
    ) -> Result<super::CanvasRenderingContext2D, Error> {
        self.app.app_thread("CanvasController::get_context");
        super::canvas::mounted_context(&self.app, &self.id, settings)
    }

    /// HTML's `toDataURL`: the bitmap, its calls so far drawn first, as a `data:` URL of a PNG
    /// file, or of `mime` `image/jpeg` or `image/webp` (any other type is PNG, as HTML allows);
    /// `data:,` for a bitmap of no pixels. A JPEG shows the bitmap over opaque black at `quality`
    /// 0–1 (0.92 otherwise); a WebP is lossless whatever `quality` asks. App thread only.
    pub fn to_data_url(&self, mime: Option<&str>, quality: Option<f64>) -> Request<String> {
        super::canvas::canvas_file(self, mime, quality, |file| match file {
            None => Ok("data:,".into()),
            Some(Ok(blob)) => Ok(format!(
                "data:{};base64,{}",
                blob.mime,
                super::options::base64_encode(&blob.bytes)
            )),
            Some(Err(error)) => Err(Error::Native(error)),
        })
    }

    /// HTML's `toBlob`: the bitmap as the file `to_data_url` writes; `None` for a bitmap of no
    /// pixels or one that could not be encoded. App thread only.
    pub fn to_blob(
        &self,
        mime: Option<&str>,
        quality: Option<f64>,
    ) -> Request<Option<super::canvas::Blob>> {
        super::canvas::canvas_file(self, mime, quality, |file| Ok(file.and_then(Result::ok)))
    }

    /// Draws `list` (native's canvas display list and the images it names) on the bitmap.
    pub fn draw(&self, list: CanvasPayload) {
        self.app.send(Command::Canvas {
            id: self.id.clone(),
            canvas: Box::new(list),
        });
    }

    /// `getImageData`: the bitmap's straight-alpha RGBA rows in the rect.
    pub fn get_image_data(&self, x: i64, y: i64, width: u32, height: u32) -> Request<Vec<u8>> {
        let id = self.id.clone();
        self.app.request(
            move |request_id| Command::CanvasRead {
                request_id,
                id,
                x,
                y,
                width,
                height,
            },
            |event| match event {
                Event::CanvasPixels(answer) => match (answer.rgba, answer.error) {
                    (_, Some(error)) => Err(Error::Native(error)),
                    (Some(rgba), None) => Ok(rgba.to_vec()),
                    (None, None) => Ok(Vec::new()),
                },
                _ => unexpected("canvas read"),
            },
        )
    }
}

/// A `dragOver`, `drop` or `dragLeave` of a drag from another app over the window, as the system
/// reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemDragAction {
    DragOver,
    Drop,
    DragLeave,
}

/// What a drag from another app carries, for `system_drag_input`.
#[derive(Clone, Debug, Default)]
pub struct DragDataInput {
    pub text: Option<String>,
    pub urls: Vec<String>,
    pub paths: Vec<String>,
    pub image: Option<ImageSource>,
}

fn native_drag_data(
    text: Option<String>,
    urls: Vec<String>,
    paths: Vec<String>,
    image: Option<ImageSource>,
) -> DragData {
    DragData {
        text,
        urls,
        paths,
        image: image.map(tarve_native::host::SystemImage::new),
    }
}

fn effect_name(effect: DropEffect) -> Result<String, Error> {
    match effect {
        DropEffect::Copy => Ok("copy".into()),
        DropEffect::Move => Ok("move".into()),
        DropEffect::Link => Ok("link".into()),
        DropEffect::None => super::invalid("drag effects are copy, move and link"),
    }
}

fn drop_effect(name: &str) -> DropEffect {
    match name {
        "copy" => DropEffect::Copy,
        "move" => DropEffect::Move,
        "link" => DropEffect::Link,
        _ => DropEffect::None,
    }
}

functions! { FUNCTIONS;
    /// The diagnostic input (`AppHandle::debug`) of a drag from another app over the window:
    /// `action` carrying `data` at `x`, `y` (window px); `effects`: what its source allows (all
    /// when empty).
    pub fn system_drag_input(action: SystemDragAction, x: f64, y: f64, data: DragDataInput, effects: &[DropEffect]) -> Result<Command, Error> {
        if !x.is_finite() || !y.is_finite() {
            return super::invalid("drag coordinates must be finite");
        }
        let action = match action {
            SystemDragAction::DragOver => "dragOver",
            SystemDragAction::Drop => "drop",
            SystemDragAction::DragLeave => "dragLeave",
        };
        let effects = effects.iter().map(|effect| effect_name(*effect)).collect::<Result<Vec<_>, _>>()?;
        Ok(Command::Input {
            action: action.into(),
            x: Some(x),
            y: Some(y),
            delta: None,
            delta_x: None,
            delta_y: None,
            text: None,
            button: 0,
            click_count: None,
            data: Some(Box::new(native_drag_data(data.text, data.urls, data.paths, data.image))),
            effects,
            pointer_type: None,
            long_press: false,
            phase: None,
            cursor: None,
        })
    }

    /// `AppHandle::text_field` of the running app's first window: a component's handler can select
    /// or edit its own field.
    pub fn text_field(id: &str) -> Result<TextFieldHandle, Error> {
        super::active_app("text_field").text_field(id)
    }
}

methods! { METHODS;
    /// Gives node `id` keyboard focus.
    pub fn focus(&self, id: &str, options: FocusOptions) -> Result<(), Error> {
        self.send(Command::Focus { id: id_of(id, "focus")?, prevent_scroll: options.prevent_scroll });
        Ok(())
    }

    /// Takes keyboard focus from node `id` (`None`: from whatever has it).
    pub fn blur(&self, id: Option<&str>) {
        self.send(Command::Blur { id: id.map(str::to_string) });
    }

    /// Moves focus as arrow keys, Tab, Enter or Escape would (a TV remote, a gamepad).
    pub fn navigate_focus(&self, action: FocusNavigation) {
        self.send(Command::NavigateFocus { action });
    }

    /// Has the screen reader speak `text`.
    pub fn announce(&self, text: &str, politeness: Politeness) {
        let politeness = match politeness {
            Politeness::Polite => None,
            Politeness::Assertive => Some("assertive".to_string()),
        };
        self.send(Command::Announce { text: text.to_string(), politeness });
    }

    /// A scroll area's (or a virtual list's) own offsets.
    pub fn scroll_to(&self, id: &str, position: ScrollToOptions) -> Result<(), Error> {
        self.send(scroll_command(id_of(id, "scroll_to")?, position)?);
        Ok(())
    }

    /// A virtual list's item `index`, `offset` px below its top.
    pub fn scroll_to_item(&self, id: &str, index: usize, offset: f64, smooth: bool) -> Result<(), Error> {
        if !offset.is_finite() {
            return super::invalid("scroll_to_item offset must be finite");
        }
        self.send(Command::ScrollToItem { id: id_of(id, "scroll_to_item")?, index, offset: (offset != 0.0).then_some(offset), smooth });
        Ok(())
    }

    /// Scrolls the scroll areas around node `id` until it shows (DOM `scrollIntoView`), once
    /// native answered where they are.
    pub fn scroll_into_view(&self, id: &str, options: ScrollIntoViewOptions) {
        let id = id.to_string();
        let app = self.clone();
        self.on_app(move |_| {
            let areas = scroll_areas_around(app.window_id(), &id);
            if areas.is_empty() {
                return;
            }
            let ids: Vec<String> = std::iter::once(id.clone()).chain(areas.iter().cloned()).collect();
            let handle = app.clone();
            app.layout(ids).then(move |boxes| {
                let Ok(boxes) = boxes else {
                    return;
                };
                let Some(target) = boxes.get(&id) else {
                    return;
                };
                let scroll = |area: &str, pick: fn(&LayoutBox) -> Option<f64>| boxes.get(area).and_then(pick).unwrap_or(0.0);
                let mut scrolled_x: f64 = areas.iter().map(|area| scroll(area, |b| b.scroll_x)).sum();
                let mut scrolled_y: f64 = areas.iter().map(|area| scroll(area, |b| b.scroll_y)).sum();
                let (mut x, mut y) = (target.x - scrolled_x, target.y - scrolled_y);
                for area in &areas {
                    let Some(view) = boxes.get(area) else {
                        continue;
                    };
                    let (scroll_x, scroll_y) = (view.scroll_x.unwrap_or(0.0), view.scroll_y.unwrap_or(0.0));
                    scrolled_x -= scroll_x;
                    scrolled_y -= scroll_y;
                    let (view_x, view_y) = (view.x - scrolled_x, view.y - scrolled_y);
                    let next_x = match view.scroll_max_x {
                        Some(max) if max != 0.0 => (scroll_x + align_delta(x, x + target.border_width, view_x, view_x + view.border_width, options.inline)).clamp(0.0, max),
                        _ => scroll_x,
                    };
                    let next_y = match view.scroll_max_y {
                        Some(max) if max != 0.0 => (scroll_y + align_delta(y, y + target.border_height, view_y, view_y + view.border_height, options.block)).clamp(0.0, max),
                        _ => scroll_y,
                    };
                    if next_x == scroll_x && next_y == scroll_y {
                        continue;
                    }
                    let position = ScrollToOptions {
                        x: (next_x != scroll_x).then_some(ScrollAxis::Offset(next_x)),
                        y: (next_y != scroll_y).then_some(ScrollAxis::Offset(next_y)),
                        smooth: options.smooth,
                    };
                    let _ = handle.scroll_to(area, position);
                    x -= next_x - scroll_x;
                    y -= next_y - scroll_y;
                }
            });
        });
    }

    /// Pointer events go to node `id` alone until released (`None`).
    pub fn capture_pointer(&self, id: Option<&str>) {
        self.send(Command::CapturePointer { id: id.map(str::to_string) });
    }

    /// The laid-out boxes of the nodes `ids` that are on screen, by id.
    pub fn layout(&self, ids: Vec<String>) -> Request<BTreeMap<String, LayoutBox>> {
        let started = Instant::now();
        self.request(
            move |request_id| Command::Layout { ids, request_id, detail: false },
            move |event| match event {
                Event::Layout(answer) => {
                    timed_read(started, true);
                    Ok(answer.boxes)
                }
                _ => unexpected("layout"),
            },
        )
    }

    /// `layout` with each box's margin, border and padding, and a grid's tracks (`detail`).
    pub fn layout_async(&self, ids: Vec<String>) -> Request<BTreeMap<String, LayoutBox>> {
        self.request(
            move |request_id| Command::Layout { ids, request_id, detail: true },
            |event| match event {
                Event::Layout(answer) => Ok(answer.boxes),
                _ => unexpected("layout"),
            },
        )
    }

    /// The focused text field and its selection (UTF-8 offsets); `None` without one.
    pub fn text_selection(&self) -> Request<Option<TextSelection>> {
        let started = Instant::now();
        self.request(
            |request_id| Command::Selection { request_id, id: None },
            move |event| match event {
                Event::Selection(answer) => {
                    timed_read(started, true);
                    Ok(answer.target.map(|id| TextSelection { id, anchor: answer.anchor, focus: answer.focus }))
                }
                _ => unexpected("selection"),
            },
        )
    }

    /// Field `id`'s handle: its selection read and set, its text edited.
    pub fn text_field(&self, id: &str) -> Result<TextFieldHandle, Error> {
        Ok(TextFieldHandle { id: id_of(id, "text_field")?, app: self.clone() })
    }

    /// Ends the IME composition under way, keeping what it typed.
    pub fn commit_composition(&self) {
        self.send(Command::EndComposition { commit: true });
    }

    /// Ends the IME composition under way, dropping what it typed.
    pub fn cancel_composition(&self) {
        self.send(Command::EndComposition { commit: false });
    }

    /// Has the focused field do `action` as its edit menu would.
    pub fn edit_action(&self, action: EditAction) {
        self.send(Command::EditAction { action: action.name().into() });
    }

    /// Drags `data` out of node `id` to other apps (while the button is held); how it ended.
    pub fn start_drag(&self, id: &str, data: DragOutData, options: DragOutOptions) -> Result<Request<DragOutResult>, Error> {
        tarve_native::host::install_drag_out();
        let id = id_of(id, "start_drag")?;
        if data.text.is_none() && data.urls.is_empty() && data.paths.is_empty() && data.image.is_none() {
            return super::invalid("start_drag needs text, urls, paths or an image");
        }
        let effects = options.effects.iter().map(|effect| effect_name(*effect)).collect::<Result<Vec<_>, _>>()?;
        let data = native_drag_data(data.text, data.urls, data.paths, data.image);
        let drag_image = options.drag_image.map(Box::new);
        Ok(self.request(
            move |request_id| Command::StartDrag { request_id, id, data, drag_image, effects },
            |event| match event {
                Event::DragOut(answer) => Ok(DragOutResult { effect: drop_effect(answer.effect), supported: answer.supported, error: answer.error }),
                _ => unexpected("start_drag"),
            },
        ))
    }

    /// Calls `callback` with the time (ms since the app's first animation frame request) once the
    /// next frame of this handle's window shows; the timer cancels it. App thread only.
    pub fn request_animation_frame(&self, callback: impl FnOnce(f64) + 'static) -> Timer {
        self.app_thread("request_animation_frame");
        let started = with_state(|state| *state.content.started.get_or_insert_with(Instant::now)).unwrap_or_else(Instant::now);
        crate::timers::request_frame_in(self.window.clone(), move |_| callback(started.elapsed().as_secs_f64() * 1000.0))
    }

    pub fn cancel_animation_frame(&self, timer: Timer) {
        timer.cancel();
    }

    /// Node `id`'s `<audio>`/`<video>` controller.
    pub fn media(&self, id: &str) -> MediaController {
        MediaController { id: id.to_string(), app: self.clone() }
    }

    /// Node `id`'s `<surface>` controller.
    pub fn surface(&self, id: &str) -> SurfaceController {
        SurfaceController { id: id.to_string(), app: self.clone() }
    }

    /// Node `id`'s `<canvas>` controller.
    pub fn canvas(&self, id: &str) -> CanvasController {
        CanvasController { id: id.to_string(), app: self.clone() }
    }

    /// Diagnostic input and resizes (`Command::Input`, `Command::Resize`), with `debug` on.
    pub fn debug(&self, command: Command) -> Result<(), Error> {
        if !matches!(command, Command::Input { .. } | Command::Resize { .. }) {
            return super::invalid("debug takes an input or a resize");
        }
        let debug = with_state(|state| state.options.debug).unwrap_or(true);
        if !debug {
            return super::invalid("enable debug to use diagnostic input and resize");
        }
        self.send(command);
        Ok(())
    }

    /// What the window holds now: its nodes, focus, frames and counters (debug windows).
    pub fn inspect(&self) -> Request<InspectSnapshot> {
        self.request(
            |request_id| Command::Inspect { request_id },
            |event| match event {
                Event::Inspect(answer) => Ok(answer.snapshot),
                _ => unexpected("inspect"),
            },
        )
    }

    /// Writes the window's picture to `path`: a PNG, or a WebP or GIF as its extension names in an
    /// app that shows images or called `tarve::host::install_image_codecs()`.
    pub fn capture(&self, path: &str) -> Request<()> {
        let path = path.to_string();
        self.request(
            move |request_id| Command::Capture { path, request_id },
            |event| match event {
                Event::Captured(answer) => answer.error.map_or(Ok(()), |error| Err(Error::Native(error))),
                _ => unexpected("capture"),
            },
        )
    }

    /// Moves the test clock `milliseconds` on (debug windows): motion jumps there.
    pub fn advance_motion(&self, milliseconds: f64) -> Request<()> {
        if !(milliseconds.is_finite() && milliseconds >= 0.0) {
            return Request::done(super::invalid("advance_motion takes a number of milliseconds of 0 or more"));
        }
        self.request(
            move |request_id| Command::MotionAdvance { milliseconds, request_id },
            |event| match event {
                Event::MotionAdvanced(answer) => answer.error.map_or(Ok(()), |error| Err(Error::Native(error.to_string()))),
                _ => unexpected("advance_motion"),
            },
        )
    }

    /// The app thread's update phases and native's frame phases, input latency and memory;
    /// `reset` starts the samples over.
    pub fn stats(&self, reset: bool) -> Request<AppStats> {
        let (request, resolver) = Request::new();
        let window = self.window.clone();
        self.run(move |state| {
            start_measuring(state);
            let app = state.content.measure.as_ref().map(Measure::update_stats).unwrap_or_default();
            if reset && let Some(measure) = &mut state.content.measure {
                measure.handlers.reset();
                measure.commit.reset();
                measure.update.reset();
            }
            let native = state.request(
                &window,
                |request_id| Command::Stats { request_id, reset },
                |event| match event {
                    Event::Stats(answer) => Ok(answer.stats),
                    _ => unexpected("stats"),
                },
            );
            super::executor::spawn_local(async move { resolver.resolve(native.await.map(|native| AppStats { app, native })) });
        });
        request
    }

    /// One reading of this window's performance (the app thread's phases, native's frame phases,
    /// the events it received and its reads of native); counting starts with the first reading.
    pub fn performance(&self) -> Request<AppPerformance> {
        let (request, resolver) = Request::new();
        let window = self.window.clone();
        self.run(move |state| {
            start_measuring(state);
            let native = state.request(
                &window,
                |request_id| Command::Stats { request_id, reset: false },
                |event| match event {
                    Event::Stats(answer) => Ok(answer.stats.phases),
                    _ => unexpected("stats"),
                },
            );
            super::executor::spawn_local(async move {
                let native = native.await;
                let reading = with_state(|state| {
                    let measure = state.content.measure.as_ref()?;
                    Some((measure.update_stats(), measure.events.clone(), measure.sync))
                })
                .flatten();
                resolver.resolve(native.and_then(|native| {
                    let (app, events, sync_requests) = reading.ok_or(Error::Closed)?;
                    Ok(AppPerformance { app, native, events, sync_requests })
                }));
            });
        });
        request
    }

    /// Calls `listener` with a reading every `interval` (100 ms at least; a slow answer does not
    /// stack readings), on the app thread's timers. App thread only.
    pub fn on_performance(&self, listener: impl FnMut(AppPerformance) + 'static, interval: Duration) -> Subscription {
        self.app_thread("on_performance");
        with_state(start_measuring);
        let reading = Rc::new(Cell::new(false));
        let listener = Rc::new(RefCell::new(listener));
        let app = self.clone();
        let timer = crate::timers::set_interval(interval.max(Duration::from_millis(100)), move || {
            if reading.replace(true) {
                return;
            }
            let listener = listener.clone();
            let reading = reading.clone();
            app.performance().then(move |result| {
                reading.set(false);
                match result {
                    Ok(reading) => (listener.borrow_mut())(reading),
                    Err(Error::Closed) => {}
                    Err(error) => super::report(format!("on_performance: {error}")),
                }
            });
        });
        Subscription::new(move || timer.cancel())
    }
}

/// `AppOptions::dev`: a panic nothing caught is shown in a message box over the window (the app
/// keeps running) and printed.
pub(crate) fn show_dev_error(message: &str) {
    eprintln!("tarve: {message}");
    let message = message.to_string();
    with_state(move |state| {
        let request = state.request(
            &None,
            |request_id| {
                Command::MessageBox(tarve_native::host::MessageBox {
                    request_id,
                    title: "Tarve: an error the app did not catch".into(),
                    message,
                    detail: String::new(),
                    buttons: vec!["Dismiss".into()],
                    default_id: Some(0),
                    cancel_id: Some(0),
                    kind: tarve_native::host::MessageBoxKind::Error,
                    checkbox: None,
                })
            },
            |_| Ok(()),
        );
        drop(request);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_are_nearest_rank() {
        let mut samples = Samples::default();
        for ms in 1..=100 {
            samples.push(f64::from(ms));
        }
        let summary = samples.summary();
        assert_eq!(
            (
                summary.count,
                summary.p50,
                summary.p95,
                summary.p99,
                summary.max
            ),
            (100, 50.0, 95.0, 99.0, 100.0)
        );
        for _ in 0..700 {
            samples.push(1.0);
        }
        assert_eq!(samples.summary().count, CAPACITY);
        assert_eq!(Samples::default().summary(), PhaseSummary::default());
    }

    #[test]
    fn scroll_into_view_aligns_as_css() {
        assert_eq!(
            align_delta(150.0, 170.0, 100.0, 200.0, ScrollAlignment::Nearest),
            0.0
        );
        assert_eq!(
            align_delta(190.0, 230.0, 100.0, 200.0, ScrollAlignment::Nearest),
            30.0
        );
        assert_eq!(
            align_delta(50.0, 70.0, 100.0, 200.0, ScrollAlignment::Nearest),
            -50.0
        );
        assert_eq!(
            align_delta(150.0, 170.0, 100.0, 200.0, ScrollAlignment::Start),
            50.0
        );
        assert_eq!(
            align_delta(150.0, 170.0, 100.0, 200.0, ScrollAlignment::Center),
            10.0
        );
    }
}
