//! `<audio>` and `<video>` (packages/core/src/media-element.ts): media the native runtime plays.
//! The element loads its `src` when it mounts and again when the source changes, sends `loop`,
//! `muted`, `volume` and `playbackRate` as they change and unloads when it goes (app/media.ts
//! `createMediaSync`); what native reports comes back as its handlers' `MediaEventInfo` and in its
//! `time` signal. Its ref's `media()` is HTMLMediaElement's methods (`MediaController`).
//!
//! Without `controls` an `<audio>` is a hidden box and a `<video>` the native picture node. With
//! `controls` an `<audio>` is the browser's bar (play, time, seek, mute); a `<video>` is a player
//! box holding the picture, a spinner or a large play button over it, its subtitle and the bar.
//! Both follow `controls` as it changes, a `<video>` its subtitle and embedded cue too.
//! As in TSX a media element takes only its accessible props, and `ariaLabel` labels its control.
use crate::api::{MediaController, use_app};
use crate::components::{Button, Circle, Path, Row, Slider, Svg, SvgNode, SvgNodes, Text, View};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{self, D_STYLE, Dom, El, Key, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::event::{
    ON_AUDIO_TRACKS_CHANGE, ON_CAN_PLAY, ON_CUE_CHANGE, ON_ENDED, ON_LOADED_METADATA, ON_MEDIA, ON_MEDIA_ERROR, ON_PAUSE, ON_PLAY, ON_PROGRESS,
    ON_SEEKED, ON_SEEKING, ON_TEXT_TRACKS_CHANGE, ON_TIME_UPDATE, ON_WAITING,
};
use crate::props::{IntoProp, Prop};
use crate::reactive::{Signal, computed, effect, on_cleanup, signal, untrack};
use crate::refs::ElementHandle;
use crate::style::{Style, StyleKey, StyleProp, StyleValue};
use crate::surface::props;
use crate::timers::set_timeout;
use crate::view::View as _;
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use tarve_native::host::{Aria, Command, MediaError, MediaState, Node as NativeNode, NodeStyle};
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

pub use tarve_native::host::MediaTrack;

/// A time signal's number type: `time={signal(0.0)}`, or a whole `signal(0)`.
pub trait Seconds: Clone + PartialEq + 'static {
    fn from_seconds(seconds: f64) -> Self;
}

impl Seconds for f64 {
    fn from_seconds(seconds: f64) -> Self {
        seconds
    }
}

impl Seconds for f32 {
    fn from_seconds(seconds: f64) -> Self {
        seconds as f32
    }
}

impl Seconds for i32 {
    fn from_seconds(seconds: f64) -> Self {
        seconds as i32
    }
}

/// `time={signal}`: the signal the reports go to (a later one takes them from then on).
impl<S: Seconds> IntoProp<Prop<Signal<S>>> for Signal<S> {
    fn into_prop(self) -> Prop<Signal<S>> {
        Prop::Static(self)
    }
}

crate::options! {
    /// A subtitle file of a `<video>` (HTML `<track kind="subtitles">`): a WebVTT `.vtt` or
    /// SubRip `.srt` path, `file://` URL, or `http(s)://` URL (with tarve's `net` feature).
    #[derive(Clone, Debug, PartialEq)]
    pub struct SubtitleTrack {
        pub src: String,
        /// What a track menu shows (`"Português"`).
        pub label: Option<String>,
        /// BCP 47 language (`"pt-BR"`).
        pub language: Option<String>,
    }
}

/// What `subtitleStyle={{ fontSize: 18 }}` builds: the cue box's style keys (others go nowhere).
#[derive(Default)]
pub struct SubtitleStyle(crate::style::BoundStyle);

impl SubtitleStyle {
    pub fn __entry<V: crate::style::IntoStyleValue<M>, M>(self, key: &str, value: V) -> Self {
        match crate::style::key(key) {
            Some(key) => SubtitleStyle(self.0.set(key, value)),
            None => self,
        }
    }
}

impl crate::object::FromMap for SubtitleStyle {
    type Map = Self;
    fn from_map(map: Self) -> Self {
        map
    }
}

impl crate::object::OptionsInfo for SubtitleStyle {
    const MEMBERS: &'static [crate::surface::PropInfo] = &[];
}

/// Fixed, or read again as what its bound values read changes.
impl IntoProp<Prop<Style>> for SubtitleStyle {
    fn into_prop(self) -> Prop<Style> {
        if self.0.bound.is_empty() {
            return Prop::Static(self.0.style);
        }
        let style = self.0;
        Prop::Dynamic(Rc::new(move || style.snapshot()))
    }
}

impl crate::props::IntoPropValue<Option<usize>> for i32 {
    fn into_prop_value(self) -> Option<usize> {
        usize::try_from(self).ok()
    }
}

impl IntoProp<Prop<Option<usize>>> for i32 {
    fn into_prop(self) -> Prop<Option<usize>> {
        Prop::Static(<Self as crate::props::IntoPropValue<Option<usize>>>::into_prop_value(self))
    }
}

/// What a media element's props ask of native (media-element.ts `MediaRequest`), and what it
/// shows.
#[derive(Default)]
pub struct MediaSettings {
    src: Option<Prop<String>>,
    looped: Option<Prop<bool>>,
    muted: Option<Prop<bool>>,
    volume: Option<Prop<f64>>,
    rate: Option<Prop<f64>>,
    auto_play: Option<Prop<bool>>,
    time: Option<Rc<dyn Fn(f64)>>,
    controls: Option<Prop<bool>>,
    subtitles: Option<Prop<Vec<SubtitleTrack>>>,
    subtitle: Option<Prop<Option<usize>>>,
    subtitle_style: Option<Prop<Style>>,
}

/// One request's values, as last sent.
#[derive(Clone, PartialEq)]
struct Request {
    src: String,
    looped: bool,
    muted: bool,
    volume: f64,
    rate: f64,
}

/// HTMLMediaElement's playbackRate range; anything else (NaN, 0, negative) is the normal rate.
pub fn clamp_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate.clamp(0.0625, 16.0) } else { 1.0 }
}

fn media(id: &str, action: &str, set: impl FnOnce(&mut MediaCommand)) {
    let mut command = MediaCommand::default();
    set(&mut command);
    crate::app::send_own(Command::Media {
        id: id.to_string(),
        action: action.into(),
        src: command.src,
        time: None,
        volume: command.volume,
        muted: command.muted,
        looped: command.looped,
        kind: command.kind,
        rate: command.rate,
        track: None,
    });
}

#[derive(Default)]
struct MediaCommand {
    src: Option<String>,
    volume: Option<f64>,
    muted: Option<bool>,
    looped: Option<bool>,
    kind: Option<String>,
    rate: Option<f64>,
}

/// A `file://` URL as its path; other sources as written (app/media.ts `resolveMediaPath`:
/// relative paths resolve from the working directory, URLs pass through).
fn media_path(src: &str) -> String {
    let Some(rest) = src.strip_prefix("file://") else {
        return src.to_string();
    };
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    let mut out = Vec::with_capacity(path.len());
    let bytes = path.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|byte| (*byte as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    let path = String::from_utf8_lossy(&out).into_owned();
    match path.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => path[1..].to_string(),
        _ => path,
    }
}

/// What the element knows of its playback (media-element.ts `MediaState`), for its handlers.
#[derive(Clone, Default)]
struct Known {
    paused: bool,
    time: f64,
    duration: Option<f64>,
    video_width: Option<u32>,
    video_height: Option<u32>,
    buffered: Option<f64>,
    filename: Option<String>,
    audio_tracks: Option<Vec<MediaTrack>>,
    text_tracks: Option<Vec<MediaTrack>>,
    cue_text: Option<String>,
    stalled: bool,
    seeking: bool,
}

/// What the controls and subtitles show of the playback, as signals.
#[derive(Clone, Copy)]
struct Shown {
    paused: Signal<bool>,
    time: Signal<f64>,
    duration: Signal<Option<f64>>,
    ended: Signal<bool>,
    loaded: Signal<bool>,
    stalled: Signal<bool>,
    error: Signal<bool>,
    /// A seek from the controls is in flight (until `seeked`).
    seeking: Signal<bool>,
    /// The embedded subtitle cue native draws no picture for.
    cue: Signal<Option<String>>,
    /// Muted from the controls, and the `muted` attribute then.
    muted: Signal<Option<(bool, bool)>>,
}

impl Shown {
    fn new() -> Self {
        Self {
            paused: signal(true),
            time: signal(0.0),
            duration: signal(None),
            ended: signal(false),
            loaded: signal(false),
            stalled: signal(false),
            error: signal(false),
            seeking: signal(false),
            cue: signal(None),
            muted: signal(None),
        }
    }

    /// A new source: nothing known yet.
    fn reset(&self) {
        self.paused.set(true);
        self.time.set(0.0);
        self.duration.set(None);
        self.ended.set(false);
        self.loaded.set(false);
        self.stalled.set(false);
        self.error.set(false);
        self.seeking.set(false);
        self.cue.set(None);
    }

    /// Muted as the element is: the controls' choice until the `muted` attribute changes.
    fn is_muted(&self, attribute: bool) -> bool {
        match self.muted.get() {
            Some((muted, at)) if at == attribute => muted,
            _ => attribute,
        }
    }
}

fn fire<P: 'static>(key: Key, handler: crate::event::On<P>, payload: P) {
    if let Some(found) = dom::with(|dom| dom.handler(key, handler.name)) {
        handler.call(&found, payload);
    }
}

/// Applies a native report to the element's state, then calls its handler (`applyMediaEvent`).
fn report(key: Key, known: &RefCell<Known>, shown: Option<Shown>, time: Option<&Rc<dyn Fn(f64)>>, report: MediaReport) {
    let state = match report {
        MediaReport::Error(error) => {
            {
                let mut known = known.borrow_mut();
                known.stalled = false;
                known.seeking = false;
            }
            if let Some(shown) = shown {
                shown.error.set(true);
                shown.seeking.set(false);
                shown.stalled.set(false);
            }
            fire(key, ON_MEDIA_ERROR, MediaErrorInfo { code: error.code, message: error.message });
            return;
        }
        MediaReport::State(state) => state,
    };
    let event = state.event.as_str();
    let info = {
        let mut next = known.borrow_mut();
        next.time = state.time;
        next.duration = state.duration.or(next.duration);
        next.paused = state.paused;
        next.video_width = state.video_width.or(next.video_width);
        next.video_height = state.video_height.or(next.video_height);
        next.buffered = state.buffered.or(next.buffered);
        if state.filename.is_some() {
            next.filename = state.filename.clone();
        }
        if state.audio_tracks.is_some() {
            next.audio_tracks = state.audio_tracks.clone();
        }
        if state.text_tracks.is_some() {
            next.text_tracks = state.text_tracks.clone();
        }
        if state.cue_text.is_some() {
            next.cue_text = state.cue_text.clone();
        }
        match event {
            "waiting" => next.stalled = true,
            "seeking" => next.seeking = true,
            _ => {}
        }
        if matches!(event, "seeked" | "loadedmetadata" | "error" | "ended") {
            next.seeking = false;
        }
        if matches!(event, "canplay" | "loadedmetadata" | "error" | "ended") {
            next.stalled = false;
        }
        if event == "ended" {
            next.paused = true;
        }
        MediaEventInfo {
            audio_tracks: next.audio_tracks.clone().unwrap_or_default(),
            text_tracks: next.text_tracks.clone().unwrap_or_default(),
            cue_text: next.cue_text.clone().unwrap_or_default(),
            current_time: next.time,
            duration: next.duration,
            paused: next.paused,
            video_width: next.video_width.unwrap_or(0),
            video_height: next.video_height.unwrap_or(0),
            buffered: next.buffered.unwrap_or(0.0),
            filename: next.filename.clone(),
            waiting: next.stalled,
            seeking: next.seeking,
        }
    };
    if let Some(shown) = shown {
        shown.time.set(info.current_time);
        shown.duration.set(info.duration);
        shown.paused.set(info.paused);
        shown.stalled.set(info.waiting);
        shown.cue.set(known.borrow().cue_text.clone());
        match event {
            "ended" => shown.ended.set(true),
            "play" => shown.ended.set(false),
            "loadedmetadata" => shown.loaded.set(true),
            _ => {}
        }
        if matches!(event, "seeked" | "ended" | "loadedmetadata") {
            shown.seeking.set(false);
        }
    }
    if let Some(time) = time {
        time(info.current_time);
    }
    let handler = match event {
        "loadedmetadata" => ON_LOADED_METADATA,
        "play" => ON_PLAY,
        "pause" => ON_PAUSE,
        "timeupdate" => ON_TIME_UPDATE,
        "seeking" => ON_SEEKING,
        "seeked" => ON_SEEKED,
        "ended" => ON_ENDED,
        "waiting" => ON_WAITING,
        "canplay" => ON_CAN_PLAY,
        "progress" => ON_PROGRESS,
        "audiotracks" => ON_AUDIO_TRACKS_CHANGE,
        "texttracks" => ON_TEXT_TRACKS_CHANGE,
        "cuechange" => ON_CUE_CHANGE,
        _ => return,
    };
    fire(key, handler, info);
}

/// The node as TSX's `accessibleProps` leaves it: its id and kind, its `aria` without `ariaLabel`
/// (which labels the control instead), and `inert`, which the element an intrinsic expands to takes.
pub(crate) fn accessible_node(el: &El, node: &mut NativeNode) {
    let mut aria = node.extra_mut().aria.take();
    if el.attr("ariaLabel").is_some()
        && let Some(aria) = aria.as_mut()
    {
        aria.label = el
            .attr("aria-label")
            .map(|label| label.as_text().into_owned())
            .or_else(|| el.attr("aria").and_then(|value| value.get::<Aria>()).and_then(|own| own.label.clone()));
    }
    let inert = node.inert;
    *node = NativeNode::blank(node.id.clone(), node.kind_name(), NodeStyle::default());
    node.inert = inert;
    node.extra_mut().aria = aria.filter(|aria| **aria != Aria::default());
}

/// `ariaLabel`, else `fallback`: what the element's control is called.
fn label(el: &El, fallback: &str) -> String {
    el.attr("ariaLabel").map(|label| label.as_text().into_owned()).filter(|label| !label.is_empty()).unwrap_or_else(|| fallback.to_string())
}

/// The element's native id, following a reactive `id` (its own made-up one while it has none).
pub(crate) fn native_id(key: Key) -> Prop<String> {
    let made = dom::id::native_id(key);
    dom::watched(key, move |own| own.app_id().map(|id| &**id).map_or_else(|| made.clone(), str::to_string))
}

fn group(label: String) -> Option<Box<tarve_native::host::Control>> {
    Some(Box::new(ControlProps { label: label.into(), ..ControlProps::new("group") }.native()))
}

/// `m:ss` or `h:mm:ss`; `--:--` when unknown.
fn clock(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds.filter(|seconds| seconds.is_finite()) else {
        return "--:--".into();
    };
    let total = seconds.max(0.0).floor() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

const PLAY: &str = "M8 5.6v12.8a1.2 1.2 0 0 0 1.84 1.02l10.1-6.4a1.2 1.2 0 0 0 0-2.04L9.84 4.58A1.2 1.2 0 0 0 8 5.6z";

/// The filled play or pause glyph (`GLYPHS`).
fn glyph(play: bool) -> SvgNodes {
    let bar = |x: f64| SvgNode::new("rect").attr("x", x).attr("y", 4.5).attr("width", 4.0).attr("height", 15.0).attr("rx", 1.4);
    SvgNodes(if play { vec![SvgNode::new("path").attr("d", PLAY)] } else { vec![bar(6.0), bar(14.0)] })
}

/// What the bar's buttons drive: the element's playback and what it shows, under its id.
#[derive(Clone)]
struct Bar {
    key: Key,
    /// What the element's render runs under: its parts' base outlives the region that asks first.
    owner: Option<crate::reactive::Owner>,
    /// The element's native id, as it follows its `id`.
    id: Prop<String>,
    /// What its parts' ids start with, once a part asks.
    base: Rc<std::cell::OnceCell<Prop<String>>>,
    label: Prop<String>,
    shown: Shown,
    muted: Option<Prop<bool>>,
}

impl Bar {
    /// Element `key`'s bar under `id`, called by its `ariaLabel`, else `fallback`.
    fn new(key: Key, id: Prop<String>, fallback: &'static str, shown: Shown, muted: Option<Prop<bool>>) -> Self {
        let owner = crate::reactive::Owner::current();
        Self { key, owner, id, base: Rc::default(), label: dom::watched(key, move |own| label(own, fallback)), shown, muted }
    }

    /// The element's controller, under the id it has now.
    fn controller(&self) -> MediaController {
        use_app().media(&untrack(|| self.id.get()))
    }

    /// A part's id (`{id}-play`), following the element's `id`; without one, after an id made
    /// for its parts (TSX names them by the element's path, no id of the app).
    fn part(&self, suffix: &'static str) -> Prop<String> {
        let base = self.base.get_or_init(|| {
            let key = self.key;
            let made = std::cell::OnceCell::new();
            let base = move || dom::watched(key, move |own| own.app_id().map(|id| &**id).map_or_else(|| made.get_or_init(crate::state::use_id).clone(), str::to_string));
            match self.owner {
                Some(owner) => owner.run(base),
                None => base(),
            }
        });
        base.clone().map(move |id| format!("{id}-{suffix}"))
    }

    fn toggle(&self) {
        if self.shown.paused.get_untracked() { self.controller().play() } else { self.controller().pause() }
    }

    fn muted(&self) -> bool {
        self.shown.is_muted(self.muted.as_ref().is_some_and(Prop::get))
    }

    /// Play, time, seek bar and mute (`controlBar`'s children); over a video its ink is light.
    fn children(&self, over_video: bool) -> Node {
        let shown = self.shown;
        let (play, mute, seek) = (self.clone(), self.clone(), self.clone());
        let mute_label = self.clone();
        let mute_text = self.clone();
        let play_button = if over_video {
            crate::view! {
                <Button id={self.part("play")} size="sm" variant="ghost" onClick={move |_| play.toggle()}
                    control={move || ControlProps::new("button").label(if shown.paused.get() { "Play" } else { "Pause" })}
                    style={{ width: 36, height: 36, padding: { left: 0, right: 0 }, radius: 18, foreground: "#fafafa", hover: { background: "rgba(255, 255, 255, 0.16)" }, active: { background: "rgba(255, 255, 255, 0.26)" } }}>
                    <Svg size={18} color="#fafafa" fill="currentColor" stroke="none" viewBox={[0, 0, 24, 24]} nodes={move || glyph(shown.paused.get())} />
                </Button>
            }
            .into_node()
        } else {
            crate::view! {
                <Button id={self.part("play")} size="sm" variant="ghost" onClick={move |_| play.toggle()}
                    control={move || ControlProps::new("button").label(if shown.paused.get() { "Play" } else { "Pause" })}
                    style={{ width: 36, height: 36, padding: { left: 0, right: 0 }, radius: 18, foreground: ThemeColor::Foreground }}>
                    <Svg size={18} fill="currentColor" stroke="none" viewBox={[0, 0, 24, 24]} nodes={move || glyph(shown.paused.get())} />
                </Button>
            }
            .into_node()
        };
        let time = move || format!("{} / {}", clock(Some(shown.time.get())), clock(shown.duration.get()));
        let time_text = if over_video {
            crate::view! { <Text id={self.part("time")} size={12} style={{ fontFamily: "monospace", shrink: 0, foreground: "#fafafa" }}>{time}</Text> }.into_node()
        } else {
            crate::view! { <Text id={self.part("time")} size={12} style={{ fontFamily: "monospace", shrink: 0 }}>{time}</Text> }.into_node()
        };
        crate::view! {
            {play_button}
            {time_text}
            <Slider id={self.part("seek")} label={self.label.clone().map(|label| format!("{label} position"))} step={0.1} min={0}
                value={move || { let time = shown.time.get(); time.min(shown.duration.get().unwrap_or(time)) }}
                max={move || shown.duration.get().unwrap_or(0.0).max(0.001)}
                style={{ flex: 1, minWidth: 40 }}
                onValueChange={move |value: f64| {
                    seek.shown.time.set(value);
                    seek.shown.seeking.set(true);
                    seek.controller().seek(value);
                }} />
            <Button id={self.part("mute")} size="sm" variant="ghost"
                control={move || ControlProps::new("button").label(if mute_label.muted() { "Unmute" } else { "Mute" })}
                onClick={move |_| {
                    let muted = untrack(|| mute.muted());
                    let attribute = untrack(|| mute.muted.as_ref().is_some_and(Prop::get));
                    mute.shown.muted.set(Some((!muted, attribute)));
                    mute.controller().set_muted(!muted);
                }}>
                {move || if mute_text.muted() { "🔇" } else { "🔊" }}
            </Button>
        }
        .into_node()
    }
}

/// A browser's audio controls bar: `width` 300 under its own style (`expandAudio`).
static AUDIO_BAR: std::sync::LazyLock<Style> = std::sync::LazyLock::new(|| {
    let padding = Sides { left: Some(10.into()), right: Some(10.into()), ..Sides::default() };
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Gap, 8)
        .with(StyleKey::Height, 54)
        .with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))
        .with(StyleKey::Radius, 27)
        .with(StyleKey::Background, ThemeColor::Muted)
        .with(StyleKey::Width, 300)
});

static CONTROLS: AttrDef = AttrDef { name: "controls", apply: |_, _| {} };

fn controls(el: &El) -> bool {
    el.attr(CONTROLS.name).is_some_and(AttrValue::as_bool)
}

/// Without controls it takes nothing of what its props write (`expandAudio`'s hidden `View`).
fn hidden(el: &El) -> bool {
    !controls(el)
}

fn audio_look(el: &El) -> Style {
    if controls(el) { AUDIO_BAR.clone() } else { Style::new() }
}

fn audio_kind(_: &Dom, el: &El) -> (&'static str, Content) {
    (if controls(el) { "row" } else { "view" }, Content::Block)
}

/// The bar, named by `ariaLabel` (`Audio`); without controls a hidden box with its id alone.
fn finish_audio(_: &Dom, el: &El, node: &mut NativeNode, style: &mut Style) {
    if controls(el) {
        accessible_node(el, node);
        node.extra_mut().control = group(label(el, "Audio"));
    } else {
        *node = NativeNode::blank(node.id.clone(), node.kind_name(), NodeStyle::default());
        *style = Style::new().with(StyleKey::Display, "none");
    }
}

tag!(
    AudioEl,
    "audio",
    Kind { defaults: Some(audio_look), resolve: Some(audio_kind), finish: Some(finish_audio), bare: Some(hidden), ..Kind::block("audio", "row") },
    [MEDIA],
    state = MediaSettings
);

/// The element with its playback kept in step with native under its native `id`
/// (`createMediaSync`); `shown` when it draws its own state.
fn sync(el: &crate::dom::Element, settings: &mut MediaSettings, video: bool, shown: Option<Shown>, id: Prop<String>) {
    let key = el.key();
    let known = Rc::new(RefCell::new(Known { paused: true, ..Known::default() }));
    let time = settings.time.take();
    el.on(ON_MEDIA, {
        let known = known.clone();
        move |reported: MediaReport| report(key, &known, shown, time.as_ref(), reported)
    });
    let loaded: Rc<RefCell<Option<(String, Request)>>> = Rc::default();
    let (src, looped, muted, volume, rate, auto_play) =
        (settings.src.clone(), settings.looped.take(), settings.muted.clone(), settings.volume.take(), settings.rate.clone(), settings.auto_play.take());
    effect({
        let loaded = loaded.clone();
        move || {
            let id = id.get();
            let request = src.as_ref().map(Prop::get).filter(|src| !src.is_empty()).map(|src| Request {
                src: media_path(&src),
                looped: looped.as_ref().is_some_and(Prop::get),
                muted: muted.as_ref().is_some_and(Prop::get),
                volume: volume.as_ref().map_or(1.0, Prop::get).clamp(0.0, 1.0),
                rate: clamp_rate(rate.as_ref().map_or(1.0, Prop::get)),
            });
            untrack(|| {
                let previous = loaded.replace(request.clone().map(|request| (id.clone(), request)));
                let previous = match previous {
                    Some((loaded_id, _)) if loaded_id != id => {
                        media(&loaded_id, "unload", |_| {});
                        None
                    }
                    previous => previous.map(|(_, request)| request),
                };
                match (previous, request) {
                    (Some(_), None) => media(&id, "unload", |_| {}),
                    (None, None) => {}
                    (previous, Some(request)) if previous.as_ref().is_none_or(|previous| previous.src != request.src) => {
                        if previous.is_some() {
                            *known.borrow_mut() = Known { paused: true, ..Known::default() };
                            if let Some(shown) = shown {
                                shown.reset();
                            }
                        }
                        media(&id, "load", |command| {
                            command.src = Some(request.src.clone());
                            command.looped = Some(request.looped);
                            command.muted = Some(request.muted);
                            command.volume = Some(request.volume);
                            command.kind = video.then(|| "video".to_string());
                        });
                        if request.rate != 1.0 {
                            media(&id, "rate", |command| command.rate = Some(request.rate));
                        }
                        if auto_play.as_ref().is_some_and(Prop::get) {
                            media(&id, "play", |_| {});
                        }
                    }
                    (Some(previous), Some(request)) => {
                        if (previous.looped, previous.muted, previous.volume) != (request.looped, request.muted, request.volume) {
                            media(&id, "set", |command| {
                                command.looped = Some(request.looped);
                                command.muted = Some(request.muted);
                                command.volume = Some(request.volume);
                            });
                        }
                        if previous.rate != request.rate {
                            media(&id, "rate", |command| command.rate = Some(request.rate));
                        }
                    }
                    (None, Some(_)) => unreachable!("a first request loads"),
                }
            });
        }
    });
    on_cleanup(move || {
        if let Some((id, _)) = loaded.borrow_mut().take() {
            media(&id, "unload", |_| {});
        }
    });
}

/// A media element's own props, as the `MEDIA` table of `$tag`'s builder.
macro_rules! media_props {
    ($tag:ty) => {
        props! {
            impl ElementProps<$tag> => MEDIA {
                /// A path, a `file://` or `http(s)://` URL.
                pub fn src(mut self, src: impl IntoProp<Prop<String>>) -> Self {
                    self.state.src = Some(src.into_prop());
                    self
                }

                /// The browser's controls: for `<audio>` the bar, for `<video>` the player.
                pub fn controls(mut self, controls: impl IntoProp<Prop<bool>>) -> Self {
                    self.state.controls = Some(controls.into_prop());
                    self
                }

                /// Plays once loaded.
                pub fn autoPlay(mut self, auto_play: impl IntoProp<Prop<bool>>) -> Self {
                    self.state.auto_play = Some(auto_play.into_prop());
                    self
                }

                pub fn r#loop(mut self, looped: impl IntoProp<Prop<bool>>) -> Self {
                    self.state.looped = Some(looped.into_prop());
                    self
                }

                pub fn muted(mut self, muted: impl IntoProp<Prop<bool>>) -> Self {
                    self.state.muted = Some(muted.into_prop());
                    self
                }

                /// 0–1.
                pub fn volume(mut self, volume: impl IntoProp<Prop<f64>>) -> Self {
                    self.state.volume = Some(volume.into_prop());
                    self
                }

                /// 0.0625–16, 1 by default: faster or slower at the same pitch.
                pub fn playbackRate(mut self, rate: impl IntoProp<Prop<f64>>) -> Self {
                    self.state.rate = Some(rate.into_prop());
                    self
                }

                /// Set to the playback position (seconds) on every report, without a render.
                pub fn time<S: Seconds>(mut self, time: impl IntoProp<Prop<Signal<S>>>) -> Self {
                    let time = time.into_prop();
                    self.state.time = Some(Rc::new(move |seconds| time.get().set(S::from_seconds(seconds))));
                    self
                }

                pub fn onLoadedMetadata(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_LOADED_METADATA, f);
                    self
                }

                pub fn onPlay(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_PLAY, f);
                    self
                }

                pub fn onPause(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_PAUSE, f);
                    self
                }

                pub fn onTimeUpdate(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_TIME_UPDATE, f);
                    self
                }

                /// A seek started (`current_time` is the target); `onSeeked` ends it.
                pub fn onSeeking(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_SEEKING, f);
                    self
                }

                pub fn onSeeked(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_SEEKED, f);
                    self
                }

                pub fn onEnded(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_ENDED, f);
                    self
                }

                /// Playback stopped for want of data.
                pub fn onWaiting(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_WAITING, f);
                    self
                }

                /// Enough data to play: after the load, and again when a `waiting` ends.
                pub fn onCanPlay(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_CAN_PLAY, f);
                    self
                }

                /// The download moved on: `buffered` is the new end of the buffered range.
                pub fn onProgress(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_PROGRESS, f);
                    self
                }

                pub fn onAudioTracksChange(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_AUDIO_TRACKS_CHANGE, f);
                    self
                }

                pub fn onTextTracksChange(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_TEXT_TRACKS_CHANGE, f);
                    self
                }

                /// The embedded subtitle shown changed: `cue_text`.
                pub fn onCueChange(self, f: impl FnMut(MediaEventInfo) + 'static) -> Self {
                    self.element().on(ON_CUE_CHANGE, f);
                    self
                }

                /// Why it cannot play, and its `code` (`network`, `format`, `decode`, `aborted`).
                pub fn onError(self, mut f: impl FnMut(String, MediaErrorInfo) + 'static) -> Self {
                    self.element().on(ON_MEDIA_ERROR, move |error: MediaErrorInfo| f(error.message.clone(), error));
                    self
                }
            }
        }
    };
}

media_props!(AudioEl);

/// Sound the native runtime plays; with `controls`, the browser's bar.
pub fn audio(props: ElementProps<AudioEl>) -> Node {
    props.render(|el, mut settings| {
        let key = el.key();
        let controls = settings.controls.take().map_or(Prop::Static(false), |controls| controls.with_default(false));
        el.attr_marking(&CONTROLS, controls.clone(), D_STYLE);
        let id = native_id(key);
        let shown = (!matches!(controls, Prop::Static(false))).then(Shown::new);
        sync(&el, &mut settings, false, shown, id.clone());
        if let Some(shown) = shown {
            let bar = Bar::new(key, id, "Audio", shown, settings.muted.take());
            el.children(crate::view::follow(controls, move |on| on.then(|| untrack(|| bar.children(false)))));
        }
        el.into_node()
    })
}

static FIT: AttrDef = AttrDef { name: "fit", apply: |_, _| {} };
/// The picture inside a player box: the box takes its placement and size.
static IN_PLAYER: AttrDef = AttrDef { name: "inPlayer", apply: |_, _| {} };

/// What the player box takes of the element's style (`expandVideo`'s `placement`).
const PLACEMENT: [StyleKey; 12] = [
    StyleKey::Position,
    StyleKey::Top,
    StyleKey::Right,
    StyleKey::Bottom,
    StyleKey::Left,
    StyleKey::Margin,
    StyleKey::Flex,
    StyleKey::Grow,
    StyleKey::Shrink,
    StyleKey::AlignSelf,
    StyleKey::Width,
    StyleKey::Height,
];

/// The player box's style: fixed while nothing reactive writes the element, else following it.
struct Placement(Prop<Style>);

impl IntoProp<StyleProp> for Placement {
    fn into_prop(self) -> StyleProp {
        match self.0 {
            Prop::Static(style) => style.into_prop(),
            Prop::Dynamic(read) => StyleProp::Dynamic(read),
        }
    }
}

/// In a player box the picture fills it: its placement is the box's.
fn prepare_video(_: &Dom, el: &El, style: Style) -> Style {
    if el.attr(IN_PLAYER.name).is_none() {
        return style;
    }
    let (width, height) = (style.contains(StyleKey::Width), style.contains(StyleKey::Height));
    let mut picture = style.filter(|key, _| !PLACEMENT.contains(&key));
    if width {
        picture.set(StyleKey::Width, "100%");
    }
    if height {
        picture.set(StyleKey::Height, "100%");
    }
    picture
}

/// The picture node: its fit (`fit`, else the style's `objectFit`, else `contain`) and its
/// control, a group labelled by `ariaLabel` (`Video`).
fn finish_video(_: &Dom, el: &El, node: &mut NativeNode, style: &mut Style) {
    accessible_node(el, node);
    let fit = el.attr("fit").map(|fit| fit.as_text().into_owned());
    node.extra_mut().fit = fit.unwrap_or_else(|| tarve_style::host::image_fit(style).unwrap_or("contain").to_string());
    node.extra_mut().control = group(label(el, "Video"));
}

tag!(
    VideoEl,
    "video",
    Kind { prepare: Some(prepare_video), finish: Some(finish_video), style_fields: true, ..Kind::block("video", "video") },
    [MEDIA, VIDEO],
    state = MediaSettings
);

media_props!(VideoEl);

props! {
    impl ElementProps<VideoEl> => VIDEO {
        /// How the picture fills the box: `contain` by default.
        ["contain", "cover", "fill", "none"]
        pub fn fit(self, fit: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&FIT, fit.into_prop().map(AttrValue::from));
            self
        }

        /// Subtitle files, loaded once each; `subtitle` picks the one shown.
        {list: SubtitleTrack}
        pub fn subtitles(mut self, subtitles: impl IntoProp<Prop<Vec<SubtitleTrack>>>) -> Self {
            self.state.subtitles = Some(subtitles.into_prop());
            self
        }

        /// The index in `subtitles` of the track shown; `None` shows none.
        pub fn subtitle(mut self, subtitle: impl IntoProp<Prop<Option<usize>>>) -> Self {
            self.state.subtitle = Some(subtitle.into_prop());
            self
        }

        /// The cue box's style (`fontSize`, colours, padding).
        {object: SubtitleStyle}
        pub fn subtitleStyle(mut self, style: impl IntoProp<Prop<Style>>) -> Self {
            self.state.subtitle_style = Some(style.into_prop());
            self
        }
    }
}

/// A subtitle cue: `text` from `start` to `end` seconds (subtitles.ts `SubtitleCue`).
#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleCue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// `[h:]mm:ss.mmm` or `,mmm` in seconds.
fn stamp(text: &str) -> Option<f64> {
    let (clock, millis) = text.trim().split_once(['.', ','])?;
    let digits: String = millis.chars().take_while(char::is_ascii_digit).take(3).collect();
    if digits.is_empty() {
        return None;
    }
    let millis: f64 = format!("{digits:0<3}").parse().ok()?;
    let parts: Vec<&str> = clock.rsplit(':').collect();
    let number = |part: Option<&&str>| part.and_then(|part| part.trim().parse::<u32>().ok());
    let (s, m) = (number(parts.first())?, number(parts.get(1))?);
    let h = match parts.get(2) {
        Some(_) => number(parts.get(2))?,
        None => 0,
    };
    Some(f64::from(h) * 3600.0 + f64::from(m) * 60.0 + f64::from(s) + millis / 1000.0)
}

/// Text without markup (`<i>`, `{\an8}`) and with its entities.
fn cue_text(lines: &[&str]) -> String {
    let joined = lines.join("\n");
    let mut out = String::with_capacity(joined.len());
    let mut skip: Option<char> = None;
    let mut chars = joined.chars().peekable();
    while let Some(c) = chars.next() {
        match (skip, c) {
            (Some(end), c) if c == end => skip = None,
            (Some(_), _) => {}
            (None, '<') => skip = Some('>'),
            (None, '{') if chars.peek() == Some(&'\\') => skip = Some('}'),
            (None, c) => out.push(c),
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ").trim().to_string()
}

/// WebVTT or SubRip text as cues sorted by start (subtitles.ts `parseSubtitles`): cue settings,
/// tags and `{\an8}` dropped, entities decoded, a cue ending before it starts left out.
pub fn parse_subtitles(source: &str) -> Vec<SubtitleCue> {
    let source = source.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();
    for block in source.split("\n\n").filter(|block| !block.trim().is_empty()) {
        let lines: Vec<&str> = block.split('\n').collect();
        let Some(timing) = lines.iter().position(|line| line.contains("-->")) else {
            continue;
        };
        let (from, rest) = lines[timing].split_once("-->").unwrap_or_default();
        let (Some(start), Some(end)) = (stamp(from), rest.split_whitespace().next().and_then(stamp)) else {
            continue;
        };
        if end <= start {
            continue;
        }
        let text = cue_text(&lines[timing + 1..]);
        if !text.is_empty() {
            cues.push(SubtitleCue { start, end, text });
        }
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}

/// The text of the cues showing at `time`; overlapping cues stack (`cueAt`).
fn cue_at(cues: &[SubtitleCue], time: f64) -> String {
    let low = cues.partition_point(|cue| cue.start <= time);
    let mut shown = Vec::new();
    for cue in cues[..low].iter().rev() {
        if shown.len() == 3 {
            break;
        }
        if cue.end > time {
            shown.insert(0, cue.text.as_str());
        }
        if time - cue.start > 60.0 {
            break;
        }
    }
    shown.join("\n")
}

/// When the text shown next changes after `time` (`nextCueChange`).
fn next_cue_change(cues: &[SubtitleCue], time: f64) -> Option<f64> {
    let mut next: Option<f64> = None;
    for cue in cues {
        if cue.start > time {
            next = Some(next.map_or(cue.start, |next| next.min(cue.start)));
            break;
        }
        if cue.end > time {
            next = Some(next.map_or(cue.end, |next| next.min(cue.end)));
        }
    }
    next
}

thread_local! {
    /// Subtitle files read, by source.
    static SUBTITLES: RefCell<FxHashMap<String, Rc<[SubtitleCue]>>> = RefCell::default();
}

/// Forgets the subtitle files read (one changed on disk).
pub fn clear_subtitle_cache() {
    SUBTITLES.with_borrow_mut(FxHashMap::clear);
}

/// The cues of `src` once read; reading starts the first time, and `loaded` changes when done. An
/// `http(s)` file comes through native's fetcher and its disk cache, as a remote image does (with
/// the `net` feature; without it only what that cache holds). What reads it runs under `owner`:
/// gone by then (the video unmounted), its answer goes nowhere.
fn subtitles(src: &str, loaded: Signal<u32>, asked: &RefCell<Vec<String>>, owner: Option<crate::reactive::Owner>) -> Option<Rc<[SubtitleCue]>> {
    if let Some(cues) = SUBTITLES.with_borrow(|known| known.get(src).cloned()) {
        return Some(cues);
    }
    if asked.borrow().iter().any(|known| known == src) {
        return None;
    }
    asked.borrow_mut().push(src.to_string());
    let source = src.to_string();
    let read = move || {
        if crate::api::canvas::is_remote(&source) {
            return tarve_native::host::fetch_image(&source).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).map_err(|error| {
                if cfg!(feature = "net") { error } else { "an http(s) subtitle needs tarve's \"net\" feature (without it, only what the download cache holds)".to_string() }
            });
        }
        std::fs::read_to_string(media_path(&source)).map_err(|error| error.to_string())
    };
    let src = src.to_string();
    let then = move |read: Result<String, String>| {
        let cues: Rc<[SubtitleCue]> = match read {
            Ok(text) => parse_subtitles(&text).into(),
            Err(error) => {
                crate::api::report(format!("subtitles {src}: {error}"));
                Rc::from(Vec::new())
            }
        };
        SUBTITLES.with_borrow_mut(|known| known.insert(src, cues));
        loaded.update(|count| *count += 1);
    };
    let spawn = move || crate::app::spawn(read, then);
    match owner {
        Some(owner) => owner.run(spawn),
        None => spawn(),
    }
    None
}

/// The cue box over the bottom of the picture (`cueBox`).
fn cue_box(id: Prop<String>, bottom: f64, text: String, style: Option<&Prop<Style>>) -> Node {
    let own = style.and_then(Prop::present).unwrap_or_default();
    let size = own.get(StyleKey::FontSize).cloned().unwrap_or_else(|| StyleValue::from(20));
    let padding = Sides { top: Some(4.into()), bottom: Some(4.into()), left: Some(10.into()), right: Some(10.into()) };
    let boxed = Style::new()
        .with(StyleKey::Background, StyleValue::from("rgba(0, 0, 0, 0.72)").coerce(StyleKey::Background))
        .with(StyleKey::Radius, 6)
        .with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))
        .overlay(&own.filter(|key, _| key != StyleKey::FontSize));
    let words = Style::new()
        .with(StyleKey::FontSize, size)
        .with(StyleKey::Foreground, StyleValue::from("#ffffff").coerce(StyleKey::Foreground))
        .with(StyleKey::TextAlign, "center")
        .with(StyleKey::WhiteSpace, "pre-wrap");
    crate::view! {
        <View id={id} style={{ position: "absolute", left: 16, right: 16, bottom: bottom, align: "center", pointerEvents: "none" }}>
            <View style={boxed}><Text style={words}>{text}</Text></View>
        </View>
    }
    .into_node()
}

/// What the middle of the picture shows (`centerOverlay`).
#[derive(Clone, Copy, PartialEq)]
enum Middle {
    Nothing,
    /// A spinner; on black before the first picture.
    Loading { black: bool },
    Play,
}

/// The spinner while the video opens or a seek is in flight, a large play button while it is
/// paused, nothing while it plays.
fn middle(bar: &Bar, middle: Middle, radius: Option<StyleValue>) -> Option<Node> {
    match middle {
        Middle::Nothing => None,
        Middle::Loading { black } => {
            let mut fill = Style::new()
                .with(StyleKey::Position, "absolute")
                .with(StyleKey::Left, 0)
                .with(StyleKey::Top, 0)
                .with(StyleKey::Right, 0)
                .with(StyleKey::Bottom, 0)
                .with(StyleKey::Align, "center")
                .with(StyleKey::Justify, "center");
            if black {
                fill.set(StyleKey::Background, StyleValue::from("#000000").coerce(StyleKey::Background));
                if let Some(radius) = radius {
                    fill.set(StyleKey::Radius, radius);
                }
            }
            Some(
                crate::view! {
                    <View id={bar.part("loading")} style={fill}>
                        <View style={{ width: 64, height: 64, radius: 32, background: "rgba(0, 0, 0, 0.5)", align: "center", justify: "center" }}>
                            <Svg id={bar.part("spinner")} control={{ role: "progress", label: "Loading" }} size={36} viewBox="0 0 24 24" strokeWidth={2.5} color="#ffffff" style={{ spin: 800 }}>
                                <Circle cx={12} cy={12} r={9} opacity={0.25} />
                                <Path d="M12 3a9 9 0 0 1 9 9" />
                            </Svg>
                        </View>
                    </View>
                }
                .into_node(),
            )
        }
        Middle::Play => {
            let play = bar.clone();
            Some(
                crate::view! {
                    <View id={bar.part("overlay")} style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, align: "center", justify: "center" }}>
                        <Button id={bar.part("big-play")} variant="ghost" control={{ role: "button", label: "Play" }} onClick={move |_| play.toggle()}
                            style={{ width: 72, height: 72, padding: { left: 0, right: 0 }, radius: 36, background: "rgba(0, 0, 0, 0.55)", foreground: "#ffffff", hover: { background: "rgba(0, 0, 0, 0.72)" }, active: { background: "rgba(0, 0, 0, 0.82)" } }}>
                            <View style={{ padding: { left: 4 } }}>
                                <Svg size={34} color="#ffffff" fill="currentColor" stroke="none" viewBox={[0, 0, 24, 24]} nodes={glyph(true)} />
                            </View>
                        </Button>
                    </View>
                }
                .into_node(),
            )
        }
    }
}

/// What a `<video>`'s player box is built from, each time it shows.
#[derive(Clone)]
struct Player {
    bar: Bar,
    controls: Prop<bool>,
    src: Option<Prop<String>>,
    subtitles: Option<Prop<Vec<SubtitleTrack>>>,
    subtitle: Option<Prop<Option<usize>>>,
    subtitle_style: Option<Prop<Style>>,
    rate: Option<Prop<f64>>,
    /// What the box takes of the element's style.
    placement: Prop<Style>,
    radius: Prop<Option<StyleValue>>,
    /// Changes as each subtitle file is read.
    loaded: Signal<u32>,
    asked: Rc<RefCell<Vec<String>>>,
}

impl Player {
    /// A subtitle track is picked (`subtitles && subtitle != null`).
    fn subtitled(&self) -> bool {
        self.subtitles.as_ref().is_some_and(|tracks| tracks.present().is_some()) && self.subtitle.as_ref().and_then(Prop::get).is_some()
    }

    /// The player box around `picture`: its subtitle and, with `controls`, its spinner or play
    /// button and its bar (`expandVideo` with controls or a subtitle shown).
    fn around(&self, picture: Node, controls: bool) -> Node {
        let (bar, shown, loaded) = (&self.bar, self.bar.shown, self.loaded);
        let src = self.src.clone();
        let middle_now = computed(move || {
            let src_given = src.as_ref().is_some_and(|src| !src.get().is_empty());
            let loading = !shown.error.get() && ((src_given && !shown.loaded.get()) || shown.seeking.get() || shown.stalled.get());
            match (loading, shown.paused.get() && shown.loaded.get()) {
                (true, _) => Middle::Loading { black: !shown.loaded.get() },
                (false, true) => Middle::Play,
                (false, false) => Middle::Nothing,
            }
        });
        // The subtitle's own clock: the reported time, moved on to each cue change while playing.
        let clock = signal(0.0);
        effect(move || clock.set(shown.time.get()));
        let cues = {
            let (tracks, subtitle, asked, owner) = (self.subtitles.clone(), self.subtitle.clone(), self.asked.clone(), self.bar.owner);
            Rc::new(move || {
                let track = subtitle.as_ref().and_then(Prop::get).and_then(|index| tracks.as_ref().and_then(|tracks| tracks.get().get(index).cloned()));
                loaded.get();
                track.map(|track| subtitles(&track.src, loaded, &asked, owner))
            })
        };
        effect({
            let (cues, rate) = (cues.clone(), self.rate.clone());
            move || {
                let playing = !shown.paused.get() && !shown.ended.get() && !shown.stalled.get();
                let time = clock.get();
                if let (true, Some(Some(cues))) = (playing, cues())
                    && let Some(next) = next_cue_change(&cues, time)
                {
                    let rate = clamp_rate(rate.as_ref().map_or(1.0, Prop::get));
                    let delay = Duration::from_secs_f64(((next - time) / rate).max(0.0)) + Duration::from_millis(5);
                    set_timeout(delay, move || clock.set(next));
                }
            }
        });
        let bottom = if controls { 56.0 } else { 16.0 };
        let subtitle_text = {
            let (bar, style) = (bar.clone(), self.subtitle_style.clone());
            move || match cues() {
                Some(Some(cues)) => Some(cue_at(&cues, clock.get())).filter(|text| !text.is_empty()),
                Some(None) => None,
                None => shown.cue.get().filter(|text| !text.is_empty()),
            }
            .map(|text| cue_box(bar.part("subtitle"), bottom, text, style.as_ref()))
        };
        let middle_node = controls.then(|| {
            let (bar, radius) = (bar.clone(), self.radius.clone());
            move || middle(&bar, middle_now.get(), radius.get())
        });
        let controls_bar = controls.then(|| {
            let children = bar.children(true);
            crate::view! {
                <Row id={bar.part("controls")} gap={8} align="center" control={bar.label.clone().map(|label| ControlProps::new("group").label(label))}
                    style={{ height: 54, padding: { left: 10, right: 10 }, radius: 27, background: "rgba(24, 24, 27, 0.72)", position: "absolute", left: 8, right: 8, bottom: 8, foreground: "#fafafa" }}>
                    {children}
                </Row>
            }
            .into_node()
        });
        crate::view! {
            <View id={bar.part("player")} style={Placement(self.placement.clone())}>
                {picture}
                {middle_node}
                {subtitle_text}
                {controls_bar}
            </View>
        }
        .into_node()
    }
}

/// The key a `<video>`'s region keeps its picture by, from one run to the next.
const PICTURE: u64 = 0;

/// Picture and sound the platform decoder plays; with `controls`, a subtitle shown or an
/// embedded cue, the player.
pub fn video(props: ElementProps<VideoEl>) -> Node {
    props.render(|el, mut settings| {
        let key = el.key();
        let (id, shown) = (native_id(key), Shown::new());
        sync(&el, &mut settings, true, Some(shown), id.clone());
        let MediaSettings { src, muted, rate, controls, subtitles, subtitle, subtitle_style, .. } = settings;
        let player = Player {
            bar: Bar::new(key, id, "Video", shown, muted),
            controls: controls.map_or(Prop::Static(false), |controls| controls.with_default(false)),
            src,
            subtitles,
            subtitle,
            subtitle_style,
            rate,
            placement: el.watched(|own| {
                let mut placement = own.own_style().filter(|key, _| PLACEMENT.contains(&key));
                if !placement.contains(StyleKey::Position) {
                    placement.set(StyleKey::Position, "relative");
                }
                placement
            }),
            radius: el.watched(|own| own.own_style().get(StyleKey::Radius).cloned()),
            loaded: signal(0),
            asked: Rc::default(),
        };
        let shape = {
            let player = player.clone();
            computed(move || {
                let controls = player.controls.get();
                (controls || player.subtitled() || shown.cue.get().is_some(), controls)
            })
        };
        let picture = Cell::new(Some(el.into_node()));
        crate::view::dynamic(move || {
            let (wrapped, controls) = shape.get();
            untrack(|| {
                let node = picture.take().unwrap_or_else(|| {
                    // Native moves no node to another parent: the window's tree goes whole.
                    dom::with(|dom| dom.replace_for(key));
                    Node::from_key(crate::keyed::claim(PICTURE).unwrap_or(key))
                });
                crate::keyed::record(PICTURE, key);
                dom::with(|dom| dom.write_attr(key, &IN_PLAYER, wrapped.then(|| AttrValue::from(true)), D_STYLE));
                if wrapped { player.around(node, controls) } else { node }
            })
        })
    })
}

impl ElementHandle {
    /// An `<audio>`'s or `<video>`'s HTMLMediaElement methods, while it is mounted.
    pub fn media(&self) -> Option<MediaController> {
        self.id().map(|id| use_app().media(&id))
    }
}

/// What native reports of a media element: its state after an event, or why it cannot play.
#[derive(Clone, Debug)]
pub enum MediaReport {
    State(MediaState),
    Error(MediaError),
}

/// What a media element's handlers receive (HTMLMediaElement's state at the event).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaEventInfo {
    /// The audio streams, known from `onAudioTracksChange`.
    pub audio_tracks: Vec<MediaTrack>,
    /// Subtitle streams inside the file, known from `onTextTracksChange`.
    pub text_tracks: Vec<MediaTrack>,
    /// The embedded subtitle cue showing now; empty when none.
    pub cue_text: String,
    pub current_time: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    pub video_width: u32,
    pub video_height: u32,
    /// End (s) of the buffered range holding the current time; 0 before it is known.
    pub buffered: f64,
    /// The served file's name, known from `loadedmetadata`.
    pub filename: Option<String>,
    /// Out of data while playing (between `waiting` and `canplay`).
    pub waiting: bool,
    /// A seek is under way (between `seeking` and `seeked`).
    pub seeking: bool,
}

/// Why a media element cannot play: `code` is `network`, `format`, `decode` or `aborted`.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaErrorInfo {
    pub code: &'static str,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use crate::testing::Headless;
    use tarve_native::host::Event;

    fn actions(app: &mut Headless) -> Vec<String> {
        app.advance(std::time::Duration::ZERO);
        app.commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::Media { id, action, src, muted, looped, volume, kind, rate, .. } => {
                    Some(format!("{id} {action} {src:?} {looped:?} {muted:?} {volume:?} {kind:?} {rate:?}"))
                }
                _ => None,
            })
            .collect()
    }

    fn position(node: &serde_json::Value, id: &str, at: &mut Vec<usize>) -> bool {
        if node["id"] == id {
            return true;
        }
        for (index, child) in node["children"].as_array().into_iter().flatten().enumerate() {
            at.push(index);
            if position(child, id, at) {
                return true;
            }
            at.pop();
        }
        false
    }

    fn press(app: &mut Headless, id: &str) {
        let document = app.document();
        let mut at = Vec::new();
        assert!(position(&document["root"], id, &mut at), "no node {id}");
        app.fire(&at, "onClick", &[]).unwrap();
    }

    fn state(id: &str, event: &str, time: f64, paused: bool) -> MediaState {
        MediaState {
            audio_tracks: None,
            buffered: None,
            cue_text: None,
            duration: Some(10.0),
            event: event.into(),
            filename: None,
            id: id.into(),
            paused,
            text_tracks: None,
            time,
            video_height: None,
            video_width: None,
        }
    }

    #[test]
    fn it_loads_sets_and_unloads_its_source() {
        let src = signal("a.mp3".to_string());
        let muted = signal(false);
        let shown = signal(true);
        let mut app = Headless::new(
            move || {
                view! {
                    <div>{move || shown.get().then(|| view! { <audio id="song" src={src} muted={muted} volume={2} playbackRate={1.5} autoPlay /> })}</div>
                }
            },
            None,
        );
        assert_eq!(
            actions(&mut app),
            [
                "song load Some(\"a.mp3\") Some(false) Some(false) Some(1.0) None None",
                "song rate None None None None None Some(1.5)",
                "song play None None None None None None"
            ]
        );
        let node = app.node("song").unwrap();
        assert_eq!((node.kind_name(), node.style.to_json().get("display").and_then(|value| value.as_str())), ("view", Some("none")));
        muted.set(true);
        assert_eq!(actions(&mut app), ["song set None Some(false) Some(true) Some(1.0) None None"]);
        src.set("file:///C:/My%20Music/b.mp3".into());
        assert_eq!(actions(&mut app)[0], "song load Some(\"C:/My Music/b.mp3\") Some(false) Some(true) Some(1.0) None None");
        shown.set(false);
        assert_eq!(actions(&mut app), ["song unload None None None None None None"]);
    }

    #[test]
    fn reports_reach_its_handlers_and_time() {
        let heard = signal(Vec::<String>::new());
        let time = signal(0.0);
        let mut app = Headless::new(
            move || {
                let hear = move |what: String| heard.update(|heard| heard.push(what));
                view! {
                    <video id="clip" src="a.mp4" time={time} ariaLabel="Trailer" aria-describedby="d" fit="cover" inert onPointerDown={move |_| {}}
                        onPlay={move |info: MediaEventInfo| hear(format!("play {} {:?}", info.current_time, info.duration))}
                        onWaiting={move |info: MediaEventInfo| hear(format!("waiting {}", info.waiting))}
                        onError={move |message: String, error: MediaErrorInfo| hear(format!("error {message} {}", error.code))} />
                }
            },
            None,
        );
        assert_eq!(actions(&mut app), ["clip load Some(\"a.mp4\") Some(false) Some(false) Some(1.0) Some(\"video\") None"]);
        let node = app.node("clip").unwrap();
        assert_eq!((node.kind_name(), node.extra().fit.as_str()), ("video", "cover"));
        assert_eq!(node.extra().control.as_ref().map(|control| (control.role.as_str(), control.label.as_str())), Some(("group", "Trailer")));
        let aria = node.extra().aria.clone().unwrap();
        assert_eq!((aria.label, aria.described_by), (None, vec!["d".to_string()]));
        assert_eq!(node.pointer_handlers, 0, "a media element takes only its accessible props");
        assert!(node.inert, "the node an intrinsic expands to takes its inert");
        app.send(Event::Media(state("clip", "play", 1.5, false)), false);
        app.send(Event::Media(state("clip", "waiting", 2.0, false)), false);
        app.send(Event::MediaError(MediaError { code: "network", id: "clip".into(), message: "offline".into() }), false);
        assert_eq!(heard.get_untracked(), ["play 1.5 Some(10.0)", "waiting true", "error offline network"]);
        assert_eq!(time.get_untracked(), 2.0);
    }

    #[test]
    fn the_audio_bar_follows_the_playback_and_drives_it() {
        let mut app = Headless::new(|| view! { <audio id="song" src="a.mp3" controls ariaLabel="Song" style={{ width: 400 }} /> }, None);
        actions(&mut app);
        let bar = app.node("song").unwrap();
        assert_eq!((bar.kind_name(), bar.children.len()), ("row", 4));
        assert_eq!(bar.extra().control.as_ref().map(|control| control.label.as_str()), Some("Song"));
        assert_eq!(bar.style.to_json().get("width").and_then(|value| value.as_f64()), Some(400.0));
        assert_eq!(app.node("song-time").unwrap().text, "0:00 / --:--");
        let label = |app: &mut Headless, id: &str| app.node(id).unwrap().extra().control.as_ref().map(|control| control.label.clone()).unwrap();
        assert_eq!(label(&mut app, "song-play"), "Play");
        app.send(Event::Media(state("song", "play", 61.0, false)), false);
        assert_eq!(app.node("song-time").unwrap().text, "1:01 / 0:10");
        assert_eq!(label(&mut app, "song-play"), "Pause");
        press(&mut app, "song-play");
        assert_eq!(actions(&mut app), ["song pause None None None None None None"]);
        press(&mut app, "song-mute");
        assert_eq!(actions(&mut app), ["song set None None Some(true) None None None"]);
        assert_eq!(label(&mut app, "song-mute"), "Unmute");
    }

    #[test]
    fn the_video_player_shows_a_spinner_then_a_play_button_and_its_subtitle() {
        clear_subtitle_cache();
        let vtt = std::env::temp_dir().join(format!("tarve-media-{}.vtt", std::process::id()));
        std::fs::write(&vtt, "WEBVTT\n\n00:00:01.000 --> 00:00:02.500\n<i>Hello</i>\n").unwrap();
        let src = vtt.to_string_lossy().into_owned();
        let mut app = Headless::new(
            move || {
                view! {
                    <video id="clip" src="a.mp4" controls style={{ width: 320, height: 180, radius: 8 }}
                        subtitles={vec![SubtitleTrack { src: src.clone(), label: None, language: None }]} subtitle={0} />
                }
            },
            None,
        );
        actions(&mut app);
        let player = app.node("clip-player").unwrap();
        assert_eq!(player.style.to_json().get("width").and_then(|value| value.as_f64()), Some(320.0));
        assert_eq!(app.node("clip").unwrap().style.to_json().get("width").and_then(|value| value.as_str()), Some("100%"));
        assert!(app.node("clip-loading").is_some() && app.node("clip-controls").is_some());
        app.send(Event::Media(state("clip", "loadedmetadata", 0.0, true)), false);
        assert!(app.node("clip-loading").is_none() && app.node("clip-big-play").is_some());
        // The file is read off the app thread.
        for _ in 0..400 {
            std::thread::sleep(Duration::from_millis(5));
            app.advance(Duration::ZERO);
            if SUBTITLES.with_borrow(|known| !known.is_empty()) {
                break;
            }
        }
        assert!(SUBTITLES.with_borrow(|known| known.get(&vtt.to_string_lossy().into_owned()).is_some_and(|cues| cues.len() == 1)));
        app.send(Event::Media(state("clip", "play", 0.5, false)), false);
        assert!(app.node("clip-subtitle").is_none());
        app.advance(Duration::from_millis(510));
        let subtitle = app.node("clip-subtitle").unwrap();
        assert_eq!(subtitle.children[0].children[0].text, "Hello");
        app.advance(Duration::from_millis(1510));
        assert!(app.node("clip-subtitle").is_none());
        let _ = std::fs::remove_file(vtt);
    }

    #[test]
    fn controls_and_ids_follow_their_signals() {
        let controls = signal(false);
        let id = signal("song".to_string());
        let mut app = Headless::new(
            move || view! { <div><audio id={id} src="a.mp3" controls={controls} class="p-2" /><video id="clip" src="a.mp4" controls={controls} /></div> },
            None,
        );
        actions(&mut app);
        let song = app.node("song").unwrap();
        assert_eq!((song.kind_name(), song.children.len(), song.style.to_json().get("display").and_then(|value| value.as_str())), ("view", 0, Some("none")));
        assert!(app.node("clip-player").is_none() && app.node("clip").is_some());
        controls.set(true);
        assert_eq!(actions(&mut app), Vec::<String>::new(), "the playback stays as it was");
        let song = app.node("song").unwrap();
        assert_eq!((song.kind_name(), song.children.len()), ("row", 4));
        assert!(app.node("song-play").is_some());
        let player = app.node("clip-player").unwrap();
        assert_eq!(&*player.children[0].id, "clip");
        assert!(app.node("clip-controls").is_some() && app.node("clip-loading").is_some());
        id.set("tune".into());
        assert_eq!(
            actions(&mut app),
            ["song unload None None None None None None", "tune load Some(\"a.mp3\") Some(false) Some(false) Some(1.0) None None"]
        );
        assert!(app.node("tune-play").is_some() && app.node("song-play").is_none());
        controls.set(false);
        actions(&mut app);
        assert_eq!(app.node("tune").unwrap().kind_name(), "view");
        assert!(app.node("tune-play").is_none() && app.node("clip-player").is_none() && app.node("clip").is_some());
    }

    #[test]
    fn an_embedded_cue_brings_the_player() {
        let mut app = Headless::new(|| view! { <video id="clip" src="a.mp4" style={{ width: 320 }} /> }, None);
        actions(&mut app);
        assert!(app.node("clip-player").is_none());
        let mut cue = state("clip", "cuechange", 1.0, false);
        cue.cue_text = Some("Hi".into());
        app.send(Event::Media(cue), false);
        assert_eq!(app.node("clip-player").unwrap().style.to_json().get("width").and_then(|value| value.as_f64()), Some(320.0));
        assert_eq!(app.node("clip-subtitle").unwrap().children[0].children[0].text, "Hi");
        assert!(app.node("clip-controls").is_none());
        assert_eq!(actions(&mut app), Vec::<String>::new());
    }

    #[test]
    fn a_hidden_audio_reads_nothing_of_its_classes() {
        let mut app = Headless::new(|| view! { <Window title="t" width={800} height={600}><audio src="a.mp3" class="p-2 md:p-4" /></Window> }, None);
        assert_ne!(app.document()["root"]["reportSize"], true);
    }

    /// What the app reports (`on_error`) from now on.
    fn reports() -> Rc<RefCell<Vec<String>>> {
        let log: Rc<RefCell<Vec<String>>> = Rc::default();
        let out = log.clone();
        crate::api::with_state(|state| state.on_error = Some(Rc::new(move |error: &crate::AppError| out.borrow_mut().push(error.message.clone()))));
        log
    }

    /// Advances `app` until `done`, for at most 2 s; whether it came.
    fn wait(app: &mut Headless, done: impl Fn(&mut Headless) -> bool) -> bool {
        for _ in 0..400 {
            if done(app) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
            app.advance(Duration::ZERO);
        }
        done(app)
    }

    /// A local HTTP server answering each `(path, status, body, milliseconds)` after that delay (any
    /// other path a 404), each request on a thread of its own; its base URL.
    #[cfg(feature = "net")]
    fn serve(routes: &'static [(&'static str, u16, &'static str, u64)]) -> String {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stream);
                    let mut line = String::new();
                    let _ = reader.read_line(&mut line);
                    let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                    loop {
                        line.clear();
                        if !reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                            break;
                        }
                    }
                    let (status, body, delay) = routes.iter().find(|route| route.0 == path).map_or((404, "", 0), |route| (route.1, route.2, route.3));
                    std::thread::sleep(Duration::from_millis(delay));
                    let reason = if status == 200 { "OK" } else { "Not Found" };
                    let head = format!("HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
                    let _ = reader.get_mut().write_all(format!("{head}{body}").as_bytes());
                });
            }
        });
        base
    }

    #[cfg(feature = "net")]
    const HELLO: &str = "WEBVTT\n\n00:00:00.000 --> 00:00:05.000\nHello\n";

    #[cfg(feature = "net")]
    #[test]
    fn http_subtitles_come_through_native_s_fetcher_without_holding_the_app() {
        static ROUTES: [(&str, u16, &str, u64); 2] = [("/ok.vtt", 200, HELLO, 0), ("/slow.vtt", 200, "WEBVTT\n\n00:00:00.000 --> 00:00:05.000\nLate\n", 400)];
        clear_subtitle_cache();
        let base = serve(&ROUTES);
        let track = |path: &str| SubtitleTrack { src: format!("{base}{path}"), label: None, language: None };
        let tracks = vec![track("/ok.vtt"), track("/missing.vtt"), track("/slow.vtt")];
        let subtitle = signal(Some(0usize));
        let mut app = Headless::new(move || view! { <video id="clip" src="a.mp4" subtitles={tracks} subtitle={subtitle} /> }, None);
        let reports = reports();
        let text = |app: &mut Headless| app.node("clip-subtitle").map(|node| node.children[0].children[0].text.clone());
        assert!(wait(&mut app, |app| text(app).as_deref() == Some("Hello")), "200: its cue shows");
        subtitle.set(Some(1));
        assert!(wait(&mut app, |_| !reports.borrow().is_empty()));
        assert!(text(&mut app).is_none(), "404: no cue");
        let said = reports.borrow()[0].clone();
        assert!(said.contains("/missing.vtt") && said.contains("404"), "{said}");
        // A slow file replaced while it loads: the track picked shows, and the slow one, in when it
        // comes (the app ran meanwhile), only once picked.
        subtitle.set(Some(2));
        app.advance(Duration::from_millis(50));
        assert!(text(&mut app).is_none());
        subtitle.set(Some(0));
        app.advance(Duration::ZERO);
        assert_eq!(text(&mut app).as_deref(), Some("Hello"));
        let slow = format!("{base}/slow.vtt");
        assert!(wait(&mut app, |_| SUBTITLES.with_borrow(|known| known.contains_key(&slow))));
        assert_eq!(text(&mut app).as_deref(), Some("Hello"));
        subtitle.set(Some(2));
        app.advance(Duration::ZERO);
        assert_eq!(text(&mut app).as_deref(), Some("Late"));
        assert_eq!(reports.borrow().len(), 1);
    }

    #[cfg(feature = "net")]
    #[test]
    fn a_video_gone_before_its_subtitles_came_takes_nothing_of_them() {
        static ROUTES: [(&str, u16, &str, u64); 1] = [("/slow.vtt", 200, HELLO, 300)];
        clear_subtitle_cache();
        let src = format!("{}/slow.vtt", serve(&ROUTES));
        let tracks = vec![SubtitleTrack { src: src.clone(), label: None, language: None }];
        let shown = signal(true);
        let mut app = Headless::new(
            move || view! { <div>{move || shown.get().then(|| view! { <video id="clip" src="a.mp4" subtitles={tracks.clone()} subtitle={0} /> })}</div> },
            None,
        );
        let reports = reports();
        app.advance(Duration::ZERO);
        shown.set(false);
        app.advance(Duration::ZERO);
        std::thread::sleep(Duration::from_millis(600));
        app.advance(Duration::ZERO);
        assert!(app.node("clip").is_none());
        assert!(SUBTITLES.with_borrow(|known| !known.contains_key(&src)), "its answer went nowhere");
        assert!(reports.borrow().is_empty());
    }

    #[cfg(not(feature = "net"))]
    #[test]
    fn without_net_an_http_subtitle_says_what_it_needs() {
        clear_subtitle_cache();
        let tracks = vec![SubtitleTrack { src: "http://127.0.0.1:9/never.vtt".into(), label: None, language: None }];
        let mut app = Headless::new(move || view! { <video id="clip" src="a.mp4" subtitles={tracks} subtitle={0} /> }, None);
        let reports = reports();
        assert!(wait(&mut app, |_| !reports.borrow().is_empty()));
        let said = reports.borrow()[0].clone();
        assert!(said.contains("never.vtt") && said.contains("\"net\" feature"), "{said}");
    }

    #[test]
    fn subtitle_files_parse_as_the_typescript_player_reads_them() {
        let cues = parse_subtitles("1\r\n00:00:02,500 --> 00:00:04,000\r\n{\\an8}A &amp; B\r\n\r\n00:00:01.000 --> 00:00:03.000 align:start\nfirst\n\n00:00:05.000 --> 00:00:04.000\nbackwards\n");
        assert_eq!(cues.iter().map(|cue| (cue.start, cue.end, cue.text.as_str())).collect::<Vec<_>>(), [(1.0, 3.0, "first"), (2.5, 4.0, "A & B")]);
        assert_eq!(cue_at(&cues, 2.6), "first\nA & B");
        assert_eq!(next_cue_change(&cues, 0.0), Some(1.0));
        assert_eq!(next_cue_change(&cues, 2.6), Some(3.0));
        assert_eq!(clock(Some(3725.0)), "1:02:05");
    }
}
