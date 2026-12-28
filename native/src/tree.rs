use crate::{
    byte_handles::{Bytes, Payload},
    event::{
        Click, Context, DiffLineClick, DiffShowMore, DiffToggleFile, DragDrop, DragStart, Escape,
        Event, Frequent, Highlight, Hover, ImageError, Key, MarkdownLink, MotionComplete,
        MotionSettled, RowHeight, Target, TextValue, ValueChange, VirtualListFocus,
        VirtualListRows, WindowFocus,
    },
    paint::{GradientGeometry, PaintGradient, PaintTarget, inner_corner_radii},
    protocol::{
        ImageSource, Node, NodeKind, NodeStyle, ScrollOrientation, StyleKey, StyleRead, StyleValue,
        TreeMutation, View,
    },
    rich::{self, DiffRow, DiffRowKind, RichContent},
    text::{
        AccessibilityTextLine, DiffPaintArea, DiffPaintDecorations, TEXT_KEYS, TextEngine,
        TextPaintHighlight,
    },
};
#[cfg(feature = "fxhash")]
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
#[cfg(test)]
use serde_json::Value;
#[cfg(not(feature = "fxhash"))]
use std::collections::{HashMap, HashSet};
use std::{
    collections::VecDeque,
    fs,
    io::Cursor,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};
use taffy::prelude::*;
use unicode_segmentation::UnicodeSegmentation;
use vello::{
    kurbo::{Affine, Cap, Join, Line, Rect as BoxRect, RoundedRect, Stroke, Vec2},
    peniko::{Blob, Color, Fill, ImageAlphaType, ImageData, ImageFormat},
};
mod boundaries;
mod canvas_nodes;
mod collection;
mod css_layout;
mod edit_menu;
pub use edit_menu::EditAction;
#[cfg(target_os = "windows")]
pub use edit_menu::EditMenu;
pub use edit_menu::TextClipboard;
mod easing;
pub(crate) use easing::validate_easing;
use easing::{MotionEasing, run_timing};
mod entries;
pub(crate) mod image_bitmaps;
pub(crate) mod offscreen;
#[cfg(test)]
pub(crate) use css_layout::css_track_list;
pub(crate) use entries::{Entries, EntryKey, NodeKey};
mod gestures;
#[cfg(target_os = "windows")]
mod icon_frame;
mod image_animations;
mod image_cache;
mod image_decode;
mod image_frames;
pub(crate) use image_decode::{raster_oriented, raster_sized, read_file_dimensions, read_header};
pub(crate) use image_frames::FrameReader;
#[cfg(test)]
pub(crate) use image_frames::testing as animated_image_files;
mod image_load;
mod images;
#[cfg(target_os = "windows")]
use icon_frame::IconFrames;
#[cfg(target_os = "windows")]
pub(crate) use icon_frame::decode_icon_frame;
#[cfg(test)]
pub(crate) use image_decode::big_probe;
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) use image_decode::decode_remote_image;
#[allow(unused_imports)]
pub(crate) use image_decode::{DecodeTarget, DecodedImage, RemoteJob, decode_remote_sized};
#[allow(unused_imports)]
use image_decode::{is_remote_image, prepare_image, rgba_image_data};
mod inherit;
mod interactivity;
mod key_scroll;
mod keyframes;
mod long_press;
mod multi_click;
mod overscroll;
mod paint_values;
mod pointer_target;
mod popup;
mod press;
#[cfg(any(windows, target_os = "linux", test))]
pub use press::DOUBLE_TAP_SLOP;
#[cfg(any(target_os = "android", target_os = "windows", test))]
pub use press::PointerKind;
pub use press::{DoubleClick, PointerDevice, WheelKind, WheelTurn};
mod rich_async;
#[cfg(test)]
pub(crate) use rich_async::RICH_SYNC_BYTES;
mod popup_menu;
mod slider;
mod sticky;
pub(crate) mod system_drag;
pub(crate) mod text_api;
mod text_client;
mod touch_select;
mod touch_target;
mod visibility;
mod wheel;
use css_layout::{LayoutStyles, layout_style, shared_layout_style};
use inherit::PointerPass;
#[allow(unused_imports)]
pub(crate) use keyframes::*;
#[allow(unused_imports)]
pub(crate) use paint_values::*;

/// Frame-time samples kept by the native debug overlay.
pub const FRAME_OVERLAY_SAMPLES: usize = 120;
/// Graph ceiling: two 60 Hz frame budgets.
const FRAME_OVERLAY_CEILING_MS: f64 = 1000.0 / 30.0;
const FRAME_OVERLAY_BUDGET_MS: f64 = 1000.0 / 60.0;

const LAYOUT_KEYS: &[StyleKey] = &[
    StyleKey::Width,
    StyleKey::Height,
    StyleKey::MinWidth,
    StyleKey::MinHeight,
    StyleKey::MaxWidth,
    StyleKey::MaxHeight,
    StyleKey::Overflow,
    StyleKey::Flex,
    StyleKey::Grow,
    StyleKey::Basis,
    StyleKey::Shrink,
    StyleKey::AspectRatio,
    StyleKey::BoxSizing,
    StyleKey::Direction,
    StyleKey::Wrap,
    StyleKey::Gap,
    StyleKey::RowGap,
    StyleKey::ColumnGap,
    StyleKey::Padding,
    StyleKey::Margin,
    StyleKey::Align,
    StyleKey::Justify,
    StyleKey::AlignSelf,
    StyleKey::AlignContent,
    StyleKey::JustifyItems,
    StyleKey::JustifySelf,
    StyleKey::Display,
    StyleKey::Columns,
    StyleKey::Rows,
    StyleKey::AutoRows,
    StyleKey::AutoColumns,
    StyleKey::GridColumn,
    StyleKey::GridRow,
    StyleKey::AutoFlow,
    StyleKey::Order,
    StyleKey::BorderWidth,
    StyleKey::Position,
    StyleKey::Top,
    StyleKey::Right,
    StyleKey::Bottom,
    StyleKey::Left,
    StyleKey::TextDirection,
];

/// Node kinds whose paint depends only on their own state, their ancestors' and their
/// layout: their subtrees may reuse what they recorded the last frame (`Tree::paint_node`).
/// An `svg` paints its compiled scene in its box with the inherited foreground (an ancestor
/// that changes re-records its subtree); a `pressable` paints as a view, its pressed state
/// repainting the frame whole and its hovered state its own subtree (`invalidate_hover_paint`).
const RETAINED_KINDS: &[&str] = &[
    "view",
    "row",
    "column",
    "text",
    "button",
    "stack",
    "svg",
    "canvas",
    "pressable",
];

/// Whether `paint_node` retains `entry`: one it does not retain repaints itself but passes
/// no change of its own on to the subtrees under it.
fn paints_retained(entry: &Entry) -> bool {
    RETAINED_KINDS.contains(&entry.node.kind.as_str()) && !entry.animates()
}

/// Whether a `LAYOUT_KEYS` and whether a `TEXT_KEYS` value differs between two styles (an
/// absent key reads as null). Interned equal styles share one allocation; otherwise only
/// the keys the styles have are compared, not a lookup in both per known key.
fn style_key_changes(next: &NodeStyle, previous: &NodeStyle) -> (bool, bool) {
    if NodeStyle::ptr_eq(next, previous) {
        return (false, false);
    }
    let (mut layout, mut text) = (false, false);
    for key in next.keys().union(previous.keys()).iter() {
        let null = &StyleValue::Null;
        if next.get(key).unwrap_or(null) != previous.get(key).unwrap_or(null) {
            layout |= LAYOUT_KEYS.contains(&key);
            text |= TEXT_KEYS.contains(&key);
        }
    }
    (layout, text)
}
const MOTION_PROPERTIES: &[&str] = &[
    "width",
    "height",
    "top",
    "right",
    "bottom",
    "left",
    "opacity",
    "radius",
    "background",
    "foreground",
    "borderColor",
    "boxShadow",
    "textShadow",
    "transform",
    "glass",
    "visibility",
];
/// Paint-only properties that can also transition when hover/active/focus/
/// disabled changes. Layout properties only animate on JS updates.
const STATE_MOTION_PROPERTIES: &[&str] = &[
    "glass",
    "transform",
    "opacity",
    "radius",
    "background",
    "foreground",
    "borderColor",
    "boxShadow",
    "textShadow",
    "visibility",
];
/// Numbers per shadow layer in a motion vector.
const BOX_SHADOW_STRIDE: usize = 9;
const TEXT_SHADOW_STRIDE: usize = 7;
const MOTION_FRAME_MS: f64 = 1000.0 / 60.0;

/// Look-back for the rate a running track moves at when it is retargeted.
const MOTION_VELOCITY_SAMPLE_MS: f64 = 1.0;

/// Share of a carried rate × duration travelled at progress `p`: zero at both ends and level
/// at the end, leaving 0 at a rate of one; it peaks at 27/256 (`p` = 1/4) and fades faster
/// than any easing settles, so a carry of at most the distance adds no overshoot.
fn carry_tail(p: f64) -> f64 {
    p * (1.0 - p).powi(3)
}

/// `carry_tail`'s rate at progress `p`.
fn carry_tail_slope(p: f64) -> f64 {
    (1.0 - p).powi(2) * (1.0 - 4.0 * p)
}

/// Caps a per-ms `rate` carried into a run of `duration_ms` from `from` toward `to`: heading
/// toward `to` it may not pass it; heading away, its coast may not pass the farther end of
/// the trip it was on.
fn bounded_carry(rate: f64, from: f64, to: f64, (a, b): (f64, f64), duration_ms: f64) -> f64 {
    let reach = if rate * (to - from) > 0.0 {
        (to - from).abs()
    } else {
        let room = if rate > 0.0 {
            a.max(b) - from
        } else {
            from - a.min(b)
        };
        room.max(0.0) * 256.0 / 27.0
    };
    let limit = reach / duration_ms;
    rate.clamp(-limit, limit)
}

fn motion_distance(a: &[f32], b: &[f32]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| f64::from(a - b).powi(2))
        .sum::<f64>()
        .sqrt()
}

#[derive(Clone, Debug)]
struct MotionTrack {
    /// Scalars hold one value; colours hold rgba; shadows hold one fixed-size
    /// chunk per layer (see the *_STRIDE constants).
    from: Vec<f32>,
    to: Vec<f32>,
    current: Vec<f32>,
    start_ms: f64,
    /// A spring's: how long it takes to come to rest.
    duration_ms: f64,
    easing: MotionEasing,
    /// Started by a hover/active/focus/disabled change rather than a JS update.
    state_driven: bool,
    /// A `style.animation` (CSS `@keyframes` from/to): how many times it runs
    /// (`f64::INFINITY` for ever) and whether every other run goes backwards.
    repeat: Option<(f64, bool)>,
    /// Per-ms rate, per component, a retargeted track starts with beyond its easing's own:
    /// it fades out over the run, so the curve leaves `from` at the speed it was moving. A
    /// spring carries it as its initial velocity.
    carry: Vec<f32>,
}

impl MotionTrack {
    fn new(
        property: &str,
        from: Vec<f32>,
        to: Vec<f32>,
        now_ms: f64,
        (duration_ms, delay_ms, easing): (f64, f64, MotionEasing),
        state_driven: bool,
    ) -> Option<Self> {
        let (from, to) = pad_motion_layers(property, from, to);
        if crate::environment::reduced_motion()
            || (matches!(property, "background" | "foreground" | "borderColor")
                && !gradient_shapes_match(&from, &to))
            || from.len() != to.len()
            || from
                .iter()
                .zip(&to)
                .all(|(a, b)| (a - b).abs() <= f32::EPSILON)
        {
            return None;
        }
        let duration_ms = match easing {
            MotionEasing::Physics(spring) => {
                Some(spring.settle_ms(&from, &to, &[])).filter(|ms| *ms > 0.0)?
            }
            _ => duration_ms,
        };
        Some(Self {
            current: from.clone(),
            from,
            to,
            start_ms: now_ms + delay_ms,
            duration_ms,
            easing,
            state_driven,
            repeat: None,
            carry: Vec::new(),
        })
    }

    /// Heads from where `running` is now toward `to` at the speed it is moving, so a
    /// reversal turns around instead of starting from rest. The run takes the share of the
    /// duration that the distance left is of the trip from `running`'s target (a reversal
    /// half-way takes half the time).
    fn retarget(
        running: &Self,
        property: &str,
        to: Vec<f32>,
        now_ms: f64,
        config: (f64, f64, MotionEasing),
        state_driven: bool,
    ) -> Option<Self> {
        let (from, _) = running.value_at(now_ms);
        let mut track = Self::new(property, from, to, now_ms, config, state_driven)?;
        if track.to == running.to {
            return Some(running.clone());
        }
        if now_ms <= running.start_ms
            || track.start_ms > now_ms
            || track.from.len() != running.from.len()
        {
            return Some(track);
        }
        let (before, _) = running.value_at(now_ms - MOTION_VELOCITY_SAMPLE_MS);
        match track.easing {
            // It goes on at the rate it moves at: that is its initial velocity, not its own.
            MotionEasing::Physics(mut spring) => {
                spring.velocity = 0.0;
                track.easing = MotionEasing::Physics(spring);
                track.carry = track
                    .from
                    .iter()
                    .zip(&before)
                    .map(|(now, before)| {
                        ((f64::from(*now) - f64::from(*before)) / MOTION_VELOCITY_SAMPLE_MS) as f32
                    })
                    .collect();
                track.duration_ms = spring.settle_ms(&track.from, &track.to, &track.carry);
                return (track.duration_ms > 0.0).then_some(track);
            }
            // A stepped run has no rate to carry.
            MotionEasing::Steps(..) => return Some(track),
            _ => {}
        }
        let trip = motion_distance(&running.to, &track.to);
        if trip > 0.0 {
            track.duration_ms *= (motion_distance(&track.from, &track.to) / trip).min(1.0);
        }
        let slope = track.easing.start_slope() / track.duration_ms;
        track.carry = (0..track.from.len())
            .map(|index| {
                let (now, to) = (f64::from(track.from[index]), f64::from(track.to[index]));
                let rate = (now - f64::from(before[index])) / MOTION_VELOCITY_SAMPLE_MS
                    - (to - now) * slope;
                let trip = (f64::from(running.from[index]), f64::from(running.to[index]));
                bounded_carry(rate, now, to, trip, track.duration_ms) as f32
            })
            .collect();
        Some(track)
    }

    /// The track sent to `to`, where it shows at `now_ms`: a run that ends at the next frame, so
    /// its end is heard (`motionComplete`) as an arrival's is. None when it shows elsewhere.
    fn arrived(&self, to: &[f32], now_ms: f64) -> Option<Self> {
        let (at, _) = self.value_at(now_ms);
        (at.len() == to.len()
            && at
                .iter()
                .zip(to)
                .all(|(a, b)| (a - b).abs() <= f32::EPSILON))
        .then(|| Self {
            from: to.to_vec(),
            to: to.to_vec(),
            current: to.to_vec(),
            start_ms: now_ms,
            duration_ms: 0.0,
            easing: MotionEasing::Linear,
            state_driven: self.state_driven,
            repeat: None,
            carry: Vec::new(),
        })
    }

    /// A `layout` track (x, y, width, height) with every box it holds moved by `by`.
    fn shifted(&self, by: Vec2) -> Self {
        let mut track = self.clone();
        for values in [&mut track.from, &mut track.to, &mut track.current] {
            values[0] += by.x as f32;
            values[1] += by.y as f32;
        }
        track
    }

    /// The track moved as far as its target moved to `to`: what is left of its run stays.
    fn rebased(&self, to: &[f32]) -> Self {
        let mut track = self.clone();
        for (index, to) in to.iter().enumerate().take(track.to.len()) {
            let delta = to - track.to[index];
            track.from[index] += delta;
            track.current[index] += delta;
            track.to[index] = *to;
        }
        track
    }

    fn value_at(&self, now_ms: f64) -> (Vec<f32>, bool) {
        if now_ms <= self.start_ms {
            return (self.from.clone(), false);
        }
        let (progress, done) = match self.repeat {
            None => {
                let progress = ((now_ms - self.start_ms) / self.duration_ms).clamp(0.0, 1.0);
                (progress, progress >= 1.0)
            }
            Some((iterations, alternate)) => {
                let runs = (now_ms - self.start_ms) / self.duration_ms;
                let done = runs >= iterations;
                let runs = runs.min(iterations);
                // The end of a run is its last instant, not the next run's start.
                let (run, progress) = if done && runs.fract() == 0.0 {
                    (runs - 1.0, 1.0)
                } else {
                    (runs.floor(), runs.fract())
                };
                let backwards = alternate && run.rem_euclid(2.0) >= 1.0;
                (if backwards { 1.0 - progress } else { progress }, done)
            }
        };
        let eased = self.easing.at(progress, self.duration_ms);
        let tail = match self.easing {
            _ if self.carry.is_empty() => 0.0,
            // A spring's carried rate is its initial velocity: per s, as its responses.
            MotionEasing::Physics(spring) if progress < 1.0 => {
                1000.0 * spring.response(progress * self.duration_ms / 1000.0).1
            }
            MotionEasing::Physics(_) => 0.0,
            _ => self.duration_ms * carry_tail(progress),
        };
        let value = self
            .from
            .iter()
            .zip(&self.to)
            .enumerate()
            .map(|(index, (from, to))| {
                let carried = self
                    .carry
                    .get(index)
                    .map_or(0.0, |rate| f64::from(*rate) * tail);
                (*from as f64 + (*to - *from) as f64 * eased + carried) as f32
            })
            .collect();
        (value, done)
    }

    fn end_ms(&self) -> f64 {
        self.start_ms + self.duration_ms * self.repeat.map_or(1.0, |(iterations, _)| iterations)
    }
}

fn motion_transition(node: &Node, property: &str) -> Option<(f64, f64, MotionEasing)> {
    let transitions = node.style.field_of(StyleKey::Transition)?;
    let config = transitions
        .field(property)
        .or_else(|| transitions.field("all"))?;
    config
        .is_object()
        .then(|| run_timing(config, 200.0, true))?
}

/// How a `layout` node moves to a new box: `transition.layout`, else `transition.all`, else a
/// transition's defaults (200 ms, ease). None: it jumps there.
fn layout_transition(node: &Node) -> Option<(f64, f64, MotionEasing)> {
    let transitions = node
        .style
        .field_of(StyleKey::Transition)
        .filter(|transitions| transitions.is_object());
    match transitions.and_then(|transitions| {
        transitions
            .field("layout")
            .or_else(|| transitions.field("all"))
    }) {
        Some(config) => config
            .is_object()
            .then(|| run_timing(config, 200.0, true))?,
        None => Some((200.0, 0.0, MotionEasing::Ease)),
    }
}

fn hex_of(colour: Color) -> String {
    let rgba = colour.to_rgba8();
    format!("#{:02x}{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b, rgba.a)
}

/// Corner radii in CSS order (top-left, top-right, bottom-right, bottom-left):
/// a number rounds every corner, an object names each corner.
pub(crate) fn corner_radii(value: View<'_>) -> Option<[f32; 4]> {
    if let Some(radius) = value.as_f64() {
        return radius.is_finite().then(|| [radius.max(0.0) as f32; 4]);
    }
    if !value.is_object() {
        return None;
    }
    Some(
        ["topLeft", "topRight", "bottomRight", "bottomLeft"].map(|corner| {
            value
                .field(corner)
                .and_then(View::as_f64)
                .filter(|radius| radius.is_finite())
                .unwrap_or(0.0)
                .max(0.0) as f32
        }),
    )
}

/// The first animation frame after `time_ms` on the grid of `frame_ms` frames from the clock's
/// start: a frame that runs late does not push the next one back.
pub(crate) fn next_frame_after(time_ms: f64, frame_ms: f64) -> f64 {
    ((time_ms / frame_ms + 1e-6).floor() + 1.0) * frame_ms
}

/// A transform as a motion vector: x, y, scaleX, scaleY, rotate (deg), skewX (deg),
/// skewY (deg), originX, originY (fractions of the box), xPercent, yPercent (CSS
/// `translate(%)`: percents of the box's own width / height); identity where unset.
fn transform_vector(transform: View<'_>) -> Vec<f32> {
    match transform.value() {
        Some(StyleValue::Transform(typed)) => {
            let fields = typed.fields();
            transform_vector_with(|key| {
                tarve_style::Transform::NAMES
                    .iter()
                    .position(|name| *name == key)
                    .and_then(|index| fields[index])
            })
        }
        _ => transform_vector_with(|key| transform.field(key).and_then(View::as_f64)),
    }
}

/// `transform_vector` of a transform whose fields `number` reads by name.
fn transform_vector_with(number: impl Fn(&str) -> Option<f64>) -> Vec<f32> {
    let scale = number("scale").unwrap_or(1.0);
    vec![
        number("x").unwrap_or(0.0) as f32,
        number("y").unwrap_or(0.0) as f32,
        number("scaleX").unwrap_or(scale) as f32,
        number("scaleY").unwrap_or(scale) as f32,
        number("rotate").unwrap_or(0.0) as f32,
        number("skewX").unwrap_or(0.0) as f32,
        number("skewY").unwrap_or(0.0) as f32,
        number("originX").unwrap_or(0.5) as f32,
        number("originY").unwrap_or(0.5) as f32,
        number("xPercent").unwrap_or(0.0) as f32,
        number("yPercent").unwrap_or(0.0) as f32,
    ]
}

/// The value a property resolves to for `state`, as a motion vector.
fn motion_value(node: &Node, property: &str, state: VisualState) -> Option<Vec<f32>> {
    match property {
        "radius" => {
            corner_radii(visual_value(node, StyleKey::Radius, state)).map(|radii| radii.to_vec())
        }
        "background" => Some(background_vector(visual_value(
            node,
            StyleKey::Background,
            state,
        ))),
        "borderColor" => Some(paint_vector(
            visual_value(node, StyleKey::BorderColor, state),
            "#e4e4e7",
        )),
        "foreground" => {
            let value = visual_value(node, StyleKey::Foreground, state);
            (value.is_string() || value.is_object()).then(|| paint_vector(value, "#18181b"))
        }
        "boxShadow" => Some(
            box_shadows(node, state)
                .iter()
                .flat_map(|shadow| {
                    let [r, g, b, a] = rgba_of(shadow.color);
                    [
                        shadow.x as f32,
                        shadow.y as f32,
                        shadow.blur as f32,
                        shadow.spread as f32,
                        r,
                        g,
                        b,
                        a,
                        if shadow.inset { 1.0 } else { 0.0 },
                    ]
                })
                .collect(),
        ),
        // x, y, scaleX, scaleY, rotate (deg), skewX (deg), skewY (deg), originX, originY
        // (fractions of the box), xPercent, yPercent.
        "transform" => Some(transform_vector(visual_value(
            node,
            StyleKey::Transform,
            state,
        ))),
        // The lens of a glass box: blur, saturate, refraction, highlight, magnify, then each
        // backdrop colour function as (its index in `ColorFunction::ALL`, its amount). A box with
        // no glass in a state has nothing to move from or to (the merge key never animates).
        "glass" => glass_params(visual_value(node, StyleKey::Glass, state)).map(|glass| {
            let mut values = vec![
                glass.blur,
                glass.saturate,
                glass.refraction,
                glass.highlight,
                glass.magnify,
            ];
            for &(function, amount) in glass.backdrop.functions() {
                let kind = crate::paint::ColorFunction::ALL
                    .iter()
                    .position(|known| *known == function)
                    .unwrap_or(0);
                values.extend([kind as f32, amount]);
            }
            values
        }),
        "textShadow" => Some(
            text_shadow(node, state)
                .map(|(x, y, blur, colour)| {
                    let [r, g, b, a] = rgba_of(colour);
                    vec![x as f32, y as f32, blur as f32, r, g, b, a]
                })
                .unwrap_or_default(),
        ),
        // 1 visible, 0 hidden: shown while the run is between them (`Tree::own_hidden`).
        "visibility" => {
            let visibility = visual_value(node, StyleKey::Visibility, state);
            if visibility.is_str("hidden") {
                Some(vec![0.0])
            } else if visibility.is_str("visible") {
                Some(vec![1.0])
            } else {
                None
            }
        }
        _ => visual_value(node, StyleKey::from_name(property)?, state)
            .as_f64()
            .map(|value| value as f32)
            .filter(|value| value.is_finite())
            .map(|value| vec![value]),
    }
}

/// Shadow lists of different lengths interpolate against transparent layers
/// with no offset, blur or spread, as CSS does; the missing side copies the
/// other side's colour (at zero alpha) and inset flag so nothing darkens.
fn pad_motion_layers(property: &str, mut from: Vec<f32>, mut to: Vec<f32>) -> (Vec<f32>, Vec<f32>) {
    let (stride, geometry, alpha) = match property {
        "boxShadow" => (BOX_SHADOW_STRIDE, 4, 7),
        "textShadow" => (TEXT_SHADOW_STRIDE, 3, 6),
        "glass" => return pad_backdrop_functions(from, to),
        _ => return (from, to),
    };
    let pad = |short: &mut Vec<f32>, long: &[f32]| {
        while short.len() < long.len() {
            let start = short.len();
            let mut layer = long[start..start + stride].to_vec();
            layer[..geometry].fill(0.0);
            layer[alpha] = 0.0;
            short.extend(layer);
        }
    };
    let longer = if from.len() < to.len() {
        to.clone()
    } else {
        from.clone()
    };
    pad(&mut from, &longer);
    pad(&mut to, &longer);
    (from, to)
}

/// Backdrop colour functions (a glass motion vector past its lens) interpolate as CSS filter
/// lists do: function by function where both lists hold the same ones in order, the shorter
/// list taking the longer one's extra functions at their identity amounts. Lists that differ
/// otherwise do not interpolate: the motion starts at its end.
fn pad_backdrop_functions(mut from: Vec<f32>, mut to: Vec<f32>) -> (Vec<f32>, Vec<f32>) {
    const LENS: usize = 5;
    if from.len() < LENS || to.len() < LENS {
        return (from, to);
    }
    let kinds =
        |values: &[f32]| -> Vec<f32> { values[LENS..].iter().step_by(2).copied().collect() };
    let (before, after) = (kinds(&from), kinds(&to));
    let common = before.len().min(after.len());
    if before[..common] != after[..common] {
        return (to.clone(), to);
    }
    let pad = |short: &mut Vec<f32>, long: &[f32]| {
        while short.len() + 1 < long.len() {
            let kind = long[short.len()];
            let identity = crate::paint::ColorFunction::ALL
                .get(kind as usize)
                .map_or(1.0, |function| function.identity());
            short.extend([kind, identity]);
        }
    };
    let longer = if from.len() < to.len() {
        to.clone()
    } else {
        from.clone()
    };
    pad(&mut from, &longer);
    pad(&mut to, &longer);
    (from, to)
}

fn box_shadows_from(values: &[f32]) -> Vec<BoxShadow> {
    values
        .as_chunks::<BOX_SHADOW_STRIDE>()
        .0
        .iter()
        .map(|layer| BoxShadow {
            x: f64::from(layer[0]),
            y: f64::from(layer[1]),
            blur: f64::from(layer[2]).max(0.0),
            spread: f64::from(layer[3]),
            color: colour_from(&layer[4..8]),
            inset: layer[8] > 0.5,
        })
        .collect()
}

fn text_shadow_from(values: &[f32]) -> Option<(f64, f64, f64, Color)> {
    (values.len() >= TEXT_SHADOW_STRIDE).then(|| {
        (
            f64::from(values[0]),
            f64::from(values[1]),
            f64::from(values[2]).max(0.0),
            colour_from(&values[3..7]),
        )
    })
}

fn motion_is_layout(property: &str) -> bool {
    matches!(
        property,
        "width" | "height" | "top" | "right" | "bottom" | "left"
    )
}
const MAX_SVG_RASTER_DIMENSION: u32 = 4096;
const MAX_VIRTUAL_MEASUREMENTS_PER_LIST: usize = 100_000;
/// Removed entries a frame may leave before the bound acts (`remove_entries`), and those that
/// may wait for the slices before a slice frees at least what was made (`release_retired_slice`).
const RETIRED_MAX: usize = 50_000;
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_ENCODED_BYTES: usize = 64 * 1024 * 1024;
const MAX_IMAGE_DECODED_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_IMAGE_CACHE_BYTES: usize = 256 * 1024 * 1024;
const MAX_IMAGE_BASE64_BYTES: usize = MAX_IMAGE_ENCODED_BYTES.div_ceil(3) * 4;

fn utf16_to_byte(text: &str, offset: usize) -> Option<usize> {
    let mut units = 0;
    for (byte, character) in text.char_indices() {
        if units == offset {
            return Some(byte);
        }
        units += character.len_utf16();
        if units > offset {
            return None;
        }
    }
    (units == offset).then_some(text.len())
}

#[derive(Clone, Copy, Default)]
struct Utf16Position {
    bytes: usize,
    units: usize,
}

impl Utf16Position {
    fn seek(&mut self, text: &str, units: usize) -> Option<usize> {
        if units < self.units {
            *self = Self::default();
        }
        self.bytes += utf16_to_byte(&text[self.bytes..], units - self.units)?;
        self.units = units;
        Some(self.bytes)
    }
}

fn explicit_highlight_ranges(
    content: &str,
    ranges: &[crate::protocol::TextHighlightRange],
) -> Vec<Range<usize>> {
    let mut starts = Utf16Position::default();
    let mut ends = starts;
    ranges
        .iter()
        .filter_map(|range| {
            if range.start >= range.end {
                return None;
            }
            let start = starts.seek(content, range.start)?;
            // Scan forward from the closer known boundary. Keep the input order,
            // including when ranges overlap or the caller gives them out of order.
            if ends.units < starts.units || ends.units > range.end {
                ends = starts;
            }
            let end = ends.seek(content, range.end)?;
            Some(start..end)
        })
        .take(50_000)
        .collect()
}

/// Non-overlapping literal matches as byte ranges of `content`.
///
/// Case-insensitive search folds each char to a single lowercase char (the
/// same simple folding a case-insensitive regex uses), searches the folded
/// text with `str::match_indices` and maps the hits back to original offsets.
/// Whether a key shows the focus ring (CSS `:focus-visible`), the browsers' heuristic:
/// keys that move focus or a selection, and Enter/Space activating a non-editable
/// control. Typing, Backspace and Mod chords do not: an app that takes keystrokes on a
/// focused view (a terminal, a canvas) keeps the ring off while the user types.
pub(crate) fn key_reveals_focus(key: &str, editable_focus: bool) -> bool {
    let unshifted = key
        .strip_prefix("Shift")
        .filter(|rest| !rest.is_empty())
        .unwrap_or(key);
    match unshifted {
        "Tab" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "Home" | "End"
        | "ModHome" | "ModEnd" | "PageUp" | "PageDown" => true,
        "Enter" | "Space" => !editable_focus,
        _ => false,
    }
}

pub(crate) fn find_literal(content: &str, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return content
            .match_indices(query)
            .map(|(start, found)| start..start + found.len())
            .collect();
    }
    fn fold(ch: char) -> char {
        let mut lower = ch.to_lowercase();
        match (lower.next(), lower.next()) {
            (Some('ς'), None) => 'σ',
            (Some(single), None) => single,
            _ => ch,
        }
    }
    let needle: String = query.chars().map(fold).collect();
    let mut offsets = Vec::new();
    let folded = if content.is_ascii() {
        content.to_ascii_lowercase()
    } else {
        let mut folded = String::with_capacity(content.len());
        for (start, ch) in content.char_indices() {
            let lower = fold(ch);
            folded.push(lower);
            if lower.len_utf8() != ch.len_utf8() {
                offsets.push((folded.len(), start + ch.len_utf8()));
            }
        }
        folded
    };
    let matches = folded
        .match_indices(needle.as_str())
        .map(|(start, found)| start..start + found.len());
    if offsets.is_empty() {
        return matches.collect();
    }
    // A match at a UTF-8 boundary uses the byte shift from the last character
    // whose folded form changed width.
    let original = |at| {
        let index = offsets.partition_point(|&(folded_end, _)| folded_end <= at);
        if index == 0 {
            at
        } else {
            let (folded_end, original_end) = offsets[index - 1];
            original_end + (at - folded_end)
        }
    };
    matches
        .map(|found| original(found.start)..original(found.end))
        .collect()
}

fn is_search_word_char(ch: char) -> bool {
    ch.is_alphabetic() || ch.is_numeric() || ch == '_'
}

fn reveal_delta(start: f64, end: f64, viewport_start: f64, viewport_end: f64, margin: f64) -> f64 {
    let margin = margin.min(((viewport_end - viewport_start) / 4.0).max(0.0));
    if start < viewport_start + margin {
        start - viewport_start - margin
    } else if end > viewport_end - margin {
        end - viewport_end + margin
    } else {
        0.0
    }
}

fn image_cache_key(node: &Node) -> Option<&str> {
    node.extra()
        .image
        .as_deref()
        .map(ImageSource::key)
        .or_else(|| (!node.extra().src.is_empty()).then_some(node.extra().src.as_str()))
}

/// A list easing from one scroll offset to another on the motion clock.
#[derive(Clone, Copy, Debug)]
struct ScrollAnimation {
    from: f64,
    to: f64,
    /// NaN until the first frame that advances it (a wheel notch arrives between frames).
    start_ms: f64,
    duration_ms: f64,
    /// A wheel notch: decelerates from the first frame (`ease-out`), and is the
    /// user's own scroll, not a programmatic one.
    wheel: bool,
    /// Per-ms rate a smooth scroll that replaced a running one goes on at (`carry_tail`).
    carry: f64,
    /// A key's trip to the end (`End`): heads for where the end is at each frame.
    to_end: bool,
}

impl ScrollAnimation {
    /// A smooth (ease-in-out) scroll from `from` to `to`, going on at the rate `running` moves.
    fn smooth(running: Option<&Self>, now_ms: f64, from: f64, to: f64, duration_ms: f64) -> Self {
        let carry = running.map_or(0.0, |running| {
            let trip = (running.from, running.to);
            bounded_carry(running.at(now_ms).1, from, to, trip, duration_ms)
        });
        Self {
            from,
            to,
            start_ms: now_ms,
            duration_ms,
            wheel: false,
            carry,
            to_end: false,
        }
    }

    /// Offset and its per-ms rate at `now_ms`, and whether the trip is over.
    fn at(&self, now_ms: f64) -> (f64, f64, bool) {
        let t = if self.start_ms.is_nan() {
            0.0
        } else {
            ((now_ms - self.start_ms) / self.duration_ms).clamp(0.0, 1.0)
        };
        if t >= 1.0 {
            return (self.to, 0.0, true);
        }
        let (eased, slope) = if self.wheel {
            (1.0 - (1.0 - t).powi(3), 3.0 * (1.0 - t).powi(2))
        } else if t < 0.5 {
            // CSS `ease-in-out`-like cubic.
            (4.0 * t * t * t, 12.0 * t * t)
        } else {
            (
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0,
                3.0 * (-2.0 * t + 2.0).powi(2),
            )
        };
        let distance = self.to - self.from;
        (
            self.from + distance * eased + self.carry * self.duration_ms * carry_tail(t),
            distance * slope / self.duration_ms + self.carry * carry_tail_slope(t),
            false,
        )
    }
}

/// How long a wheel notch takes to ease to its offset.
const WHEEL_EASE_MS: f64 = 140.0;

/// How long a wheel notch eases over `distance` when the area already moves at `velocity`
/// (per ms): a notch starting slower than that shortens instead, so its ease-out leaves at
/// that speed and the scroll never brakes on a notch in the direction it is going.
fn wheel_ease_ms(distance: f64, velocity: f64) -> f64 {
    if velocity * distance > 0.0 && 3.0 * distance.abs() < velocity.abs() * WHEEL_EASE_MS {
        3.0 * distance / velocity
    } else {
        WHEEL_EASE_MS
    }
}

/// A remote (`http(s)://`) image source that failed: not fetched again while it stays shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteImageState {
    Failed,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Dirty {
    pub layout: bool,
    pub text: bool,
    pub paint: bool,
    /// The layout changed for a reason no entry's dirty flags record (the window, a loaded
    /// image, a running size transition): the next layout covers the whole tree.
    pub full: bool,
    /// The look changed for a reason `Tree::paint_changed` does not record (state, scroll,
    /// motion, a loaded image, a whole layout): no subtree reuses last frame's paint.
    pub full_paint: bool,
}
impl Dirty {
    fn all() -> Self {
        Self {
            layout: true,
            text: true,
            paint: true,
            full: true,
            full_paint: true,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct VisualState {
    hovered: bool,
    active: bool,
    focused: bool,
    focus_visible: bool,
    disabled: bool,
    /// An ancestor marked `group` is hovered (Tailwind's `group-hover:`).
    group_hovered: bool,
    /// The node showing `active` is an ancestor marked `group` or inside one (`group-active:`).
    group_active: bool,
    /// The focused node is this one or a descendant (CSS `:focus-within`).
    pub(crate) focus_within: bool,
    /// The window is not the active one (`inactive` styles, inactive selections).
    inactive: bool,
}

/// A press on a `draggable` node. It stays pending until the pointer travels
/// past the drag threshold, so an ordinary click on a draggable still clicks.
struct PointerDrag {
    id: String,
    origin: (f64, f64),
    active: bool,
}

/// How far (logical px) a press travels and still clicks, unless the runtime sets the system's
/// (`Tree::set_drag_threshold`; Windows: SM_CXDRAG/SM_CYDRAG).
const DRAG_THRESHOLD: f64 = 4.0;

struct ScrollDrag {
    id: String,
    axis: ScrollbarAxis,
    grab: f64,
}

/// The row a grid key goes to: the one nearest a place (content px of the rows' scroll area),
/// the one beside a row, after it (`true`) or before it, or the last (`true`) or first row.
enum RovingTarget {
    At(f64),
    Beside(String, bool),
    Edge(bool),
}

/// A grid key's row a virtual list had not mounted: the list scrolled towards it, and the
/// layout in which the list has rendered at that offset focuses it.
struct PendingRoving {
    group: String,
    scroll: String,
    target: RovingTarget,
    /// The scroll offset asked for; the list renders it as its `virtualList` control value.
    offset: f64,
    /// The Shift key that moved it, which the row it lands on gets (`multiselect_key`).
    extend: Option<String>,
}

/// Rows a virtual list has not mounted before (`.0`) and after (`.1`) the ones it has.
type Unmounted = (bool, bool);

#[derive(Clone)]
struct VirtualRowAnchor {
    row_id: String,
    viewport_delta: f64,
    edge: VirtualAnchorEdge,
}

struct VirtualListRestore {
    list_id: String,
    anchor: Option<VirtualRowAnchor>,
    following_tail: bool,
    initial_layout: bool,
    bottom_aligned: bool,
    scroll_request: Option<crate::protocol::VirtualListScrollRequest>,
}

#[derive(Clone, Copy)]
enum VirtualAnchorEdge {
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollbarAxis {
    Horizontal,
    Vertical,
}

enum SelectableTextHit {
    Miss,
    Blocked,
    Text(String),
}

/// How `Tree::focus_by` gives a node keyboard focus.
#[derive(Clone, Copy)]
struct FocusHow {
    /// The focus ring shows (`:focus-visible`): keyboard and app focus, not a press.
    visible: bool,
    /// Its scroll ancestors scroll to show it and its ring (no DOM `preventScroll`).
    scroll: bool,
    /// A text field selects its whole value (keyboard focus), not a caret at the end.
    select_all: bool,
}

/// What a press on something that cannot take focus does with keyboard focus.
enum PressFocus {
    Focus(String),
    Keep,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UserSelectMode {
    None,
    Text,
    All,
}

#[derive(Clone, Debug, PartialEq)]
struct StaticTextSelection {
    anchor_id: String,
    anchor: usize,
    focus_id: String,
    focus: usize,
    atomic_root: Option<String>,
}

#[derive(Clone, Debug)]
struct ImeComposition {
    target: String,
    base_value: String,
    replace_start: usize,
    replace_end: usize,
    original_caret: usize,
    original_anchor: Option<usize>,
    preedit: String,
    cursor: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
struct ImeBlock {
    target: String,
    boundary_seen: bool,
    /// The IME's session on the field ended since (`ime_finish`): a window enables the IME
    /// there again (`ime_enabled`) before it sends the field anything new.
    ended: bool,
}

struct ImeDisplay {
    node: Node,
    value: String,
    marked_range: (usize, usize),
    cursor_range: Option<(usize, usize)>,
}

struct EditLayout {
    node: Node,
    value: String,
    caret: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessibilityScrollAlignment {
    Top,
    Bottom,
}

/// `key` in the state style `state_key` (`hover`, …), unless it is null there (a null in a state
/// style leaves the key as it was).
#[inline]
fn state_value(node: &Node, state_key: StyleKey, key: StyleKey) -> Option<&StyleValue> {
    style_state_value(&node.style, state_key, key)
}

#[inline]
fn style_state_value(style: &NodeStyle, state_key: StyleKey, key: StyleKey) -> Option<&StyleValue> {
    style
        .get(state_key)?
        .as_style()?
        .get(key)
        .filter(|value| !matches!(value, StyleValue::Null))
}

#[inline]
fn visual_value(node: &Node, key: StyleKey, state: VisualState) -> View<'_> {
    visual_value_of(&node.style, key, state)
}

/// `visual_value` of a style.
fn visual_value_of(style: &NodeStyle, key: StyleKey, state: VisualState) -> View<'_> {
    let mut value = style.get(key);
    let mut over = |on: bool, state_key: StyleKey| {
        if on && let Some(candidate) = style_state_value(style, state_key, key) {
            value = Some(candidate);
        }
    };
    over(state.group_hovered && !state.disabled, StyleKey::GroupHover);
    over(state.group_active && !state.disabled, StyleKey::GroupActive);
    over(state.inactive, StyleKey::Inactive);
    over(state.hovered && !state.disabled, StyleKey::Hover);
    over(state.focus_within, StyleKey::FocusWithin);
    over(state.active && !state.disabled, StyleKey::Active);
    over(state.focused, StyleKey::Focus);
    over(state.focus_visible, StyleKey::FocusVisible);
    over(state.disabled, StyleKey::Disabled);
    View::of(value, key)
}

/// Whether the node's style sets `key` directly or in any of its state styles.
fn style_sets_anywhere(node: &Node, key: StyleKey) -> bool {
    node.style.contains(key)
        || crate::protocol::schema::STATE_STYLE_KEYS
            .iter()
            .any(|state| {
                node.style
                    .get(*state)
                    .and_then(StyleValue::as_style)
                    .is_some_and(|style| style.contains(key))
            })
}

fn visual_string<'a>(
    node: &'a Node,
    key: StyleKey,
    fallback: &'a str,
    state: VisualState,
) -> &'a str {
    debug_assert!(
        crate::protocol::keyword_key(key),
        "{} holds typed strings",
        key.name()
    );
    visual_value(node, key, state).as_str().unwrap_or(fallback)
}

/// A colour key's colour for `state`: what `color` reads of its string, `fallback`'s for a value
/// that is no string.
fn visual_color(node: &Node, key: StyleKey, fallback: &str, state: VisualState) -> Color {
    style_color(visual_value(node, key, state), fallback)
}

/// The node's own `foreground` for `state`, as `current_foreground` takes it: `None` for
/// `currentColor`; a value that is no string reads as `fallback`.
fn own_foreground(node: &Node, fallback: &str, state: VisualState) -> Option<Color> {
    let value = visual_value(node, StyleKey::Foreground, state);
    if !value.is_string() {
        return (!fallback.eq_ignore_ascii_case("currentColor")).then(|| color(fallback));
    }
    if value
        .as_str()
        .is_some_and(|value| value.eq_ignore_ascii_case("currentColor"))
    {
        return None;
    }
    string_color(value)
}

/// The selection colour of a node that sets none.
const DEFAULT_SELECTION: &str = "#dbeafe";

/// A selection's colour. An authored `selectionColor` stays as it is in an inactive window unless
/// the node's `inactive.selectionColor` says otherwise, as in Chrome; the default one turns to
/// `window`'s (the root's) `inactive.selectionColor`, else to its grey, as systems draw it.
fn selection_color(node: &Node, state: VisualState, window: Option<&Node>) -> Color {
    if let Some(authored) = string_color(visual_value(node, StyleKey::SelectionColor, state)) {
        return authored;
    }
    if !state.inactive {
        return color(DEFAULT_SELECTION);
    }
    window
        .and_then(|window| window.style.get(StyleKey::Inactive)?.as_style())
        .and_then(|style| string_color(style.at(StyleKey::SelectionColor)))
        .unwrap_or_else(|| inactive_selection(color(DEFAULT_SELECTION)))
}

/// `active` as the grey of the same relative luminance: text keeps its contrast on it.
fn inactive_selection(active: Color) -> Color {
    let [r, g, b, a] = active.to_rgba8().to_u8_array();
    let linear = |channel: u8| {
        let c = f32::from(channel) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let encoded = if luminance <= 0.003_130_8 {
        12.92 * luminance
    } else {
        1.055 * luminance.powf(1.0 / 2.4) - 0.055
    };
    let grey = (encoded * 255.0).round() as u8;
    Color::from_rgba8(grey, grey, grey, a)
}

#[cfg(test)]
#[test]
fn an_inactive_selection_keeps_its_relative_luminance() {
    // Red's relative luminance, 0.2126, is #7f7f7f's: black text keeps its 5.25:1 contrast.
    let red = inactive_selection(Color::from_rgb8(255, 0, 0));
    assert_eq!(red.to_rgba8().to_u8_array(), [0x7f, 0x7f, 0x7f, 255]);
    let translucent = inactive_selection(Color::from_rgba8(0, 0, 255, 128));
    assert_eq!(
        translucent.to_rgba8().to_u8_array(),
        [0x4c, 0x4c, 0x4c, 128]
    );
}

fn visual_number(node: &Node, key: StyleKey, fallback: f32, state: VisualState) -> f32 {
    visual_value(node, key, state)
        .as_f64()
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
}

fn visual_state_overrides(node: &Node, key: StyleKey, state: VisualState) -> bool {
    let sets = |on: bool, state_key: StyleKey| on && state_value(node, state_key, key).is_some();
    sets(state.hovered && !state.disabled, StyleKey::Hover)
        || sets(state.group_hovered && !state.disabled, StyleKey::GroupHover)
        || sets(state.group_active && !state.disabled, StyleKey::GroupActive)
        || sets(state.inactive, StyleKey::Inactive)
        || sets(state.focus_within, StyleKey::FocusWithin)
        || sets(state.active && !state.disabled, StyleKey::Active)
        || sets(state.focused, StyleKey::Focus)
        || sets(state.focus_visible, StyleKey::FocusVisible)
        || sets(state.disabled, StyleKey::Disabled)
}

/// The running transition or animation of `key` that shows, unless `state`'s style replaces it.
fn visual_motion(entry: &Entry, key: StyleKey, state: VisualState) -> Option<&MotionTrack> {
    entry
        .motion(key.name())
        .filter(|track| track.state_driven || !visual_state_overrides(&entry.node, key, state))
}

/// `visual_motion` as a hit test takes it on a box a press may style: where the press's look
/// (`active`, `groupActive`) sets `key`, `state` leaves out what the pointer turns on and off
/// (that look, `hover`, `groupHover`) and no transition to or from them shows, so the box takes
/// the pointer as it rests and what the press shrinks or moves keeps it.
fn resting_motion(
    entry: &Entry,
    key: StyleKey,
    state: VisualState,
) -> (VisualState, Option<&MotionTrack>) {
    let press = VisualState {
        active: true,
        group_active: true,
        ..VisualState::default()
    };
    if !visual_state_overrides(&entry.node, key, press) {
        return (state, visual_motion(entry, key, state));
    }
    let rest = VisualState {
        active: false,
        group_active: false,
        hovered: false,
        group_hovered: false,
        ..state
    };
    let track = entry
        .motion(key.name())
        .filter(|track| !track.state_driven && !visual_state_overrides(&entry.node, key, rest));
    (rest, track)
}

/// The `groupActive`-styled nodes in the `group` of each node a press is on, worked out when the
/// press begins or the tree changes (`Tree::refresh_press_groups`), not for each paint or frame.
#[derive(Default)]
struct PressGroups {
    pressed: Option<PressGroup>,
    linger: Option<PressGroup>,
    /// Counts the changes of the two, for `Tree::sync_state_transitions` to tell a held press
    /// from a changed one without walking their members.
    generation: u64,
}

#[derive(PartialEq)]
struct PressGroup {
    /// The node the press is on: a list for another one is stale.
    held: String,
    /// Sorted (`holds`).
    members: Vec<String>,
}

/// `group`'s members while the press is still on its node.
fn press_group_for<'a>(group: Option<&'a PressGroup>, held: Option<&str>) -> &'a [String] {
    match group {
        Some(group) if held == Some(group.held.as_str()) => &group.members,
        _ => &[],
    }
}

/// Whether the sorted `ids` hold `id`.
fn holds(ids: &[String], id: &str) -> bool {
    ids.binary_search_by(|probe| probe.as_str().cmp(id)).is_ok()
}

fn visual_motion_number(entry: &Entry, key: StyleKey, fallback: f32, state: VisualState) -> f32 {
    visual_motion(entry, key, state)
        .and_then(|track| track.current.first().copied())
        .unwrap_or_else(|| visual_number(&entry.node, key, fallback, state))
}

fn visual_optional_number(node: &Node, key: StyleKey, state: VisualState) -> Option<f64> {
    visual_value(node, key, state).as_f64()
}

/// The box's four corner radii for `state`, following a running `radius` transition.
fn visual_corner_radii(entry: &Entry, state: VisualState) -> [f64; 4] {
    corner_radii_with(entry, visual_motion(entry, StyleKey::Radius, state), state)
}

/// The box's four corner radii for `state`, at `track`'s value while it runs.
fn corner_radii_with(entry: &Entry, track: Option<&MotionTrack>, state: VisualState) -> [f64; 4] {
    let animated = track.and_then(|track| <[f32; 4]>::try_from(track.current.as_slice()).ok());
    let value = visual_value(&entry.node, StyleKey::Radius, state);
    animated
        .or_else(|| corner_radii(value))
        .or_else(|| {
            let painted = Tree::painted_rect(entry);
            percent_corner_radii(value, painted.width().min(painted.height()))
        })
        .unwrap_or([0.0; 4])
        .map(f64::from)
}

/// `border-radius: 50%` (per corner too): a percentage of the box. CSS rounds each corner as an
/// ellipse of its width and height percentages; a circle of the shorter side is the same on a
/// square and a pill on a longer box, as CSS draws it once radii are scaled to fit.
pub(crate) fn percent_corner_radii(value: View<'_>, side: f64) -> Option<[f32; 4]> {
    let one = |value: View<'_>| -> Option<f32> {
        if let Some(number) = value.as_f64() {
            return Some(number.max(0.0) as f32);
        }
        let percent: f64 = match value.value() {
            Some(&StyleValue::Length(percent, tarve_style::Unit::Percent)) => percent,
            _ => value.as_str()?.trim().strip_suffix('%')?.parse().ok()?,
        };
        Some((side * percent / 100.0).max(0.0) as f32)
    };
    if value.is_string() {
        return one(value).map(|radius| [radius; 4]);
    }
    if !value.is_object() {
        return None;
    }
    Some(
        ["topLeft", "topRight", "bottomRight", "bottomLeft"]
            .map(|corner| value.field(corner).and_then(one).unwrap_or(0.0)),
    )
}

/// `Node::display_text`, borrowed but for a password's bullets.
fn shown_text(node: &Node) -> std::borrow::Cow<'_, str> {
    if node.kind == "input"
        && node.input_type == "password"
        && node
            .extra()
            .value
            .as_deref()
            .is_some_and(|value| !value.is_empty())
    {
        std::borrow::Cow::Owned(node.display_text())
    } else {
        std::borrow::Cow::Borrowed(node.text_value())
    }
}

fn input_display_index(node: &Node, value: &str, actual_index: usize) -> usize {
    if node.kind == "input" && node.input_type == "password" {
        let actual_index = floor_boundary(value, actual_index.min(value.len()));
        value[..actual_index].graphemes(true).count() * '•'.len_utf8()
    } else {
        floor_boundary(value, actual_index.min(value.len()))
    }
}

/// The width a field's text lays out in: its content box. A `textarea` wraps at it; an `input`
/// keeps one line (shaped `NoWrap`) and aligns in it (`textAlign`).
fn field_wrap_width(node: &Node, available: f32) -> Option<f32> {
    matches!(node.kind.as_str(), "input" | "textarea").then_some(available)
}

fn input_actual_index(node: &Node, value: &str, display_index: usize) -> usize {
    if node.kind == "input" && node.input_type == "password" {
        let graphemes = display_index / '•'.len_utf8();
        value
            .grapheme_indices(true)
            .nth(graphemes)
            .map(|(index, _)| index)
            .unwrap_or(value.len())
    } else {
        floor_boundary(value, display_index.min(value.len()))
    }
}

fn valid_number_edit(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let mut exponent_at = None;
    for (index, ch) in value.char_indices() {
        if matches!(ch, 'e' | 'E') {
            if exponent_at.is_some() {
                return false;
            }
            exponent_at = Some(index);
        }
    }
    let (mantissa, exponent) = exponent_at.map_or((value, None), |index| {
        (&value[..index], Some(&value[index + 1..]))
    });
    let mantissa_body = mantissa.strip_prefix(['+', '-']).unwrap_or(mantissa);
    if mantissa_body
        .chars()
        .any(|ch| !ch.is_ascii_digit() && ch != '.')
        || mantissa_body.chars().filter(|ch| *ch == '.').count() > 1
    {
        return false;
    }
    if let Some(exponent) = exponent {
        if !mantissa_body.chars().any(|ch| ch.is_ascii_digit()) {
            return false;
        }
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        exponent.chars().all(|ch| ch.is_ascii_digit())
    } else {
        true
    }
}

/// A retained node, shared: painting and hit testing hold it while the tree changes
/// (copying a node per painted box cost a tenth of a frame). Writes copy it only while shared.
#[derive(Clone, Debug)]
pub struct SharedNode(
    Arc<Node>,
    std::cell::Cell<u8>,
    std::cell::Cell<Option<SimpleStyle>>,
);

/// What `paint_simple` reads from a plain node's style besides its colours, parsed once per
/// version of the node (a colour or text write keeps it, `keep_simple_paint`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SimpleStyle {
    radii: [f32; 4],
    padding: [f32; 4],
    font_size: f32,
}

impl PartialEq for SharedNode {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl SharedNode {
    pub fn new(node: Node) -> Self {
        Self(
            Arc::new(node),
            std::cell::Cell::new(0),
            std::cell::Cell::new(None),
        )
    }

    /// This version of the node: any write after it makes another (`DerefMut` copies a node
    /// held here too), so holding it tells whether the node changed since.
    pub(crate) fn version(&self) -> Arc<Node> {
        self.0.clone()
    }

    /// The node's `SimpleStyle`, parsed on first use.
    fn simple_style(&self) -> SimpleStyle {
        if let Some(style) = self.2.get() {
            return style;
        }
        let style = SimpleStyle {
            radii: corner_radii(self.0.style.at(StyleKey::Radius)).unwrap_or([0.0; 4]),
            padding: self.0.insets(StyleKey::Padding),
            font_size: self.0.font_size(14.0),
        };
        self.2.set(Some(style));
        style
    }

    /// Keeps the `simple_paint` answer across a write that cannot change it: a solid colour
    /// for `background` or `foreground`, or a plain text's content.
    fn keep_simple_paint(&self, (known, style): (u8, Option<SimpleStyle>)) {
        self.1.set(known);
        self.2.set(style);
    }

    /// Whether the node paints as a plain box or text (`simple_paint`), worked out once per
    /// version of the node: any write through `DerefMut` forgets it.
    fn simple_paint(&self) -> bool {
        match self.1.get() {
            1 => false,
            2 => true,
            _ => {
                let simple = simple_paint(&self.0);
                self.1.set(if simple { 2 } else { 1 });
                simple
            }
        }
    }
}

impl std::ops::Deref for SharedNode {
    type Target = Node;
    fn deref(&self) -> &Node {
        &self.0
    }
}

impl std::ops::DerefMut for SharedNode {
    fn deref_mut(&mut self) -> &mut Node {
        self.1.set(0);
        self.2.set(None);
        Arc::make_mut(&mut self.0)
    }
}

/// Style keys a plain box or text may set and still paint through `paint_simple`: layout,
/// a solid background and corner radius, and the font. Anything else (borders, shadows,
/// state styles, transforms, opacity, motion…) takes the full paint.
const SIMPLE_PAINT_KEYS: &[StyleKey] = &[
    StyleKey::Width,
    StyleKey::Height,
    StyleKey::MinWidth,
    StyleKey::MinHeight,
    StyleKey::MaxWidth,
    StyleKey::MaxHeight,
    StyleKey::Flex,
    StyleKey::Grow,
    StyleKey::Basis,
    StyleKey::Shrink,
    StyleKey::AspectRatio,
    StyleKey::BoxSizing,
    StyleKey::Direction,
    StyleKey::Wrap,
    StyleKey::Gap,
    StyleKey::RowGap,
    StyleKey::ColumnGap,
    StyleKey::Padding,
    StyleKey::Margin,
    StyleKey::Align,
    StyleKey::Justify,
    StyleKey::AlignSelf,
    StyleKey::AlignContent,
    StyleKey::JustifyItems,
    StyleKey::JustifySelf,
    StyleKey::Columns,
    StyleKey::Rows,
    StyleKey::AutoRows,
    StyleKey::AutoColumns,
    StyleKey::GridColumn,
    StyleKey::GridRow,
    StyleKey::AutoFlow,
    StyleKey::Order,
    StyleKey::Position,
    StyleKey::Top,
    StyleKey::Right,
    StyleKey::Bottom,
    StyleKey::Left,
    StyleKey::Background,
    StyleKey::Radius,
    StyleKey::Foreground,
    StyleKey::FontSize,
    StyleKey::FontWeight,
    StyleKey::FontFamily,
    StyleKey::LineHeight,
    StyleKey::TextAlign,
    StyleKey::TextDirection,
    StyleKey::Cursor,
];

/// A solid colour a plain box paints: not a gradient, theme object, function or currentColor.
fn plain_colour(value: &StyleValue) -> bool {
    match value {
        StyleValue::Color(_) => true,
        StyleValue::Str(colour) => {
            !colour.contains('(') && !colour.eq_ignore_ascii_case("currentColor")
        }
        _ => false,
    }
}

/// A view, row, column or plain text whose paint is its background and its text alone.
fn simple_paint(node: &Node) -> bool {
    if !matches!(node.kind.as_str(), "view" | "row" | "column" | "text")
        || node.extra().control.is_some()
        || node.portal
        || node.extra().highlight.is_some()
        || node.rich.is_some()
        || node.extra().runs.is_some()
        || node.disabled
    {
        return false;
    }
    node.style.iter().all(|(key, value)| {
        SIMPLE_PAINT_KEYS.contains(&key)
            && match key {
                StyleKey::Background | StyleKey::Foreground => plain_colour(value),
                StyleKey::Radius => matches!(value, StyleValue::Number(_)),
                _ => true,
            }
    })
}

pub struct Entry {
    pub node: SharedNode,
    pub(crate) children: Vec<NodeKey>,
    pub(crate) parent: Option<NodeKey>,
    layout_id: Option<NodeId>,
    layout_dirty: bool,
    /// The layout change `layout_dirty` stands for is only `top`, `right`, `bottom` or `left`:
    /// `build_layout` updates the inset of the layout style it has instead of building one.
    inset_only: bool,
    structure_dirty: bool,
    measure_dirty: bool,
    /// It or something it holds changed since `build_layout` last went through it
    /// (`mark_dirty_paths`): a build skips subtrees without.
    subtree_dirty: bool,
    /// Far offscreen at a whole layout: sized and placed, its subtree left as it was until
    /// `finish_deferred_subtree` (see `defer_offscreen_subtrees`).
    pub(crate) layout_deferred: bool,
    /// What the index holds of this node (`NodeFlags::of` its node).
    flags: NodeFlags,
    pub rect: BoxRect,
    pub(crate) bounds: BoxRect,
    pub scroll_x: f64,
    pub scroll_max_x: f64,
    pub scroll: f64,
    pub scroll_max: f64,
    /// What few entries hold (`EntryRare`): none for the others.
    rare: Option<Box<EntryRare>>,
    /// Visual state at the last state-transition sync.
    last_state: VisualState,
}

/// What an entry holds that few have: a single-line field's scroll, a virtual list's anchoring,
/// running motions. Apart from the entry (`Entry::rare`), so the others are smaller. Kept once
/// made until the entry is made again: its motions' table is reused as it was.
#[derive(Default)]
struct EntryRare {
    /// Sideways scroll of a single-line `Input`'s text in its content box (see `input_scroll_x`).
    /// For a `TextArea` that keeps its lines whole, where its scroll range starts in its text's
    /// coordinates: left of 0 where right-to-left lines overflow (`scroll_x` counts from there).
    input_scroll_x: f64,
    virtual_anchor: Option<VirtualRowAnchor>,
    virtual_following_tail: bool,
    virtual_initial_layout: bool,
    virtual_scroll_generation: u64,
    motions: HashMap<String, MotionTrack>,
    /// A node whose colours read `currentcolor` (`NodeFlags::CURRENT_COLOR`): its style as it
    /// came, while the node holds it resolved (`Tree::resolve_current_colours`).
    authored_style: Option<NodeStyle>,
    /// What that resolution read: its parent's colour, the scheme and its state.
    current: Option<(tarve_style::Rgba, bool, VisualState)>,
}

impl EntryRare {
    /// Holds nothing an entry without one would not: every field as made, the motions' table
    /// never grown.
    fn is_default(&self) -> bool {
        self.input_scroll_x.to_bits() == 0
            && self.virtual_anchor.is_none()
            && !self.virtual_following_tail
            && !self.virtual_initial_layout
            && self.virtual_scroll_generation == 0
            && self.motions.capacity() == 0
            && self.authored_style.is_none()
            && self.current.is_none()
    }
}

impl Entry {
    /// Its running transitions and animations by property (`motion_tracks_for_node`).
    fn motions(&self) -> Option<&HashMap<String, MotionTrack>> {
        self.rare.as_deref().map(|rare| &rare.motions)
    }

    fn motion(&self, property: &str) -> Option<&MotionTrack> {
        self.motions()?.get(property)
    }

    /// Whether a transition or animation runs on it.
    fn animates(&self) -> bool {
        self.motions().is_some_and(|motions| !motions.is_empty())
    }

    fn rare_mut(&mut self) -> &mut EntryRare {
        self.rare.get_or_insert_with(Box::default)
    }

    /// Its node's style as it came: before `Tree::resolve_current_colours` resolved its colours.
    fn authored_style(&self) -> &NodeStyle {
        self.rare
            .as_deref()
            .and_then(|rare| rare.authored_style.as_ref())
            .unwrap_or(&self.node.style)
    }

    /// Sideways scroll of a single-line `Input`'s text in its content box (`Tree::input_scroll_x`);
    /// a `TextArea`'s scroll origin (`EntryRare::input_scroll_x`).
    pub(crate) fn input_scroll_x(&self) -> f64 {
        self.rare.as_deref().map_or(0.0, |rare| rare.input_scroll_x)
    }

    /// Moves a `TextArea`'s sideways scroll range to start at `origin` (`EntryRare::input_scroll_x`),
    /// its text kept where it shows.
    fn set_scroll_origin_x(&mut self, origin: f64) {
        let previous = self.input_scroll_x();
        if previous.to_bits() != origin.to_bits() {
            self.scroll_x += previous - origin;
            self.rare_mut().input_scroll_x = origin;
        }
    }

    fn virtual_anchor(&self) -> Option<&VirtualRowAnchor> {
        self.rare.as_deref()?.virtual_anchor.as_ref()
    }

    fn virtual_following_tail(&self) -> bool {
        self.rare
            .as_deref()
            .is_some_and(|rare| rare.virtual_following_tail)
    }

    fn virtual_initial_layout(&self) -> bool {
        self.rare
            .as_deref()
            .is_some_and(|rare| rare.virtual_initial_layout)
    }

    fn virtual_scroll_generation(&self) -> u64 {
        self.rare
            .as_deref()
            .map_or(0, |rare| rare.virtual_scroll_generation)
    }
}

/// Taffy's measure of a leaf: text, diff, video and image intrinsic sizes.
#[allow(clippy::too_many_arguments)]
fn measure_leaf(
    text: &mut TextEngine,
    nodes: &Entries,
    images: &image_cache::ImageCache,
    videos: &HashMap<String, crate::video::VideoFrame>,
    inputs: taffy::tree::LayoutInput,
    context: Option<&mut NodeKey>,
    style: &Style,
    inline: &mut taffy::InlineLayout,
) -> taffy::tree::LayoutOutput {
    let context = context.map(|key| *key);
    // A new text left unshaped (`Tree::prepare_dirty_texts`) is shaped once a layout reaches it.
    if let Some(id) = context
        && !text.unshaped.is_empty()
        && text.unshaped.contains(&id)
    {
        #[cfg(test)]
        {
            text.shaped_when_measured += 1;
        }
        text.prepare(&nodes[id].node);
    }
    let mut output = taffy::compute_leaf_layout(
        inputs,
        style,
        |_, _| 0.0,
        |known, available| {
            let Some(id) = context else {
                return Size::ZERO;
            };
            let node = &nodes[id].node;
            let mut measured = Size::ZERO;
            if node.is_text() {
                let max_width = if matches!(node.kind.as_str(), "text" | "markdown") {
                    known.width.or(match available.width {
                        AvailableSpace::Definite(w) => Some(w),
                        AvailableSpace::MinContent => Some(0.0),
                        _ => None,
                    })
                } else {
                    None
                };
                // A text dropped far offscreen (`TextEngine::evict`) answers from its sizes;
                // a width it was never measured at shapes it again.
                if text.evicted.contains_key(&id) && text.cached_size(id, max_width).is_none() {
                    text.prepare(node);
                }
                // Controls inside the text (`Tree::build_layout`) lie in its lines.
                let (w, h) = if inline.items.is_empty() {
                    text.measure(id, max_width)
                } else {
                    text.measure_inline(id, max_width, inline)
                };
                measured = Size {
                    width: w + text.code_gutter_inset(node),
                    height: h,
                };
            } else if node.kind == "diff" {
                let (w, h) = text.measure_diff(node);
                measured = Size {
                    width: w,
                    height: h,
                };
            } else if node.kind == "video" {
                // HTML: 300×150 until the video's own size is known.
                let (width, height) = videos.get(&node.id).map_or((300.0, 150.0), |frame| {
                    (frame.width as f32, frame.height as f32)
                });
                let ratio = width / height;
                measured = Size {
                    width: known.height.map(|h| h * ratio).unwrap_or(width),
                    height: known.width.map(|w| w / ratio).unwrap_or(height),
                };
            } else if let Some((width, height)) =
                image_cache_key(node).and_then(|key| images.natural(key))
            {
                let ratio = width as f32 / height as f32;
                measured = Size {
                    width: known.height.map(|h| h * ratio).unwrap_or(width as f32),
                    height: known.width.map(|w| w / ratio).unwrap_or(height as f32),
                };
            }
            Size {
                width: known.width.unwrap_or(measured.width),
                height: known.height.unwrap_or(measured.height),
            }
        },
    );
    // Text reports its first line's baseline, so `align: baseline` lines text up by it
    // rather than by the box's bottom edge (Taffy's fallback for a leaf without one).
    if inputs.run_mode == taffy::RunMode::PerformLayout
        && let Some(id) = context
        && nodes[id].node.is_text()
        && let Some(baseline) = text.first_baseline(id)
    {
        use taffy::ResolveOrZero;
        let top = if matches!(nodes[id].node.kind, NodeKind::Button | NodeKind::Input) {
            // Its line is painted centred in its box (`paint_node`), whatever its padding.
            (output.size.height - text.measure(id, None).1) / 2.0
        } else {
            let width = inputs.parent_size.width;
            style.padding.top.resolve_or_zero(width, |_, _| 0.0)
                + style.border.top.resolve_or_zero(width, |_, _| 0.0)
        };
        output.baselines.first = Some(top + baseline);
    }
    output
}

fn motion_tracks_for_node(
    node: &Node,
    previous: Option<&Entry>,
    now_ms: f64,
) -> HashMap<String, MotionTrack> {
    // Every track is one of MOTION_PROPERTIES and needs a `transition` to start or survive an
    // update, or an `animation`: without either there is none, and no style value need be read.
    // A `layout` node's move (`animate_layout_moves`) goes on while it keeps `layout`.
    if !node.style.at(StyleKey::Transition).is_object()
        && node
            .style
            .field_of(StyleKey::Animation)
            .is_none_or(|value| !value.is_object())
    {
        return previous
            .and_then(|entry| entry.motion("layout"))
            .filter(|_| node.extra().layout)
            .map(|track| HashMap::from_iter([("layout".to_string(), track.clone())]))
            .unwrap_or_default();
    }
    let mut motions = previous
        .and_then(Entry::motions)
        .cloned()
        .unwrap_or_default();
    if !motions.is_empty() && !node.extra().layout {
        motions.remove("layout");
    }
    // JS updates animate the base style; state styles transition separately.
    let base = VisualState::default();
    for property in MOTION_PROPERTIES {
        let target = motion_value(node, property, base);
        if let Some(previous) = previous {
            let previous_target = motion_value(&previous.node, property, base);
            if target == previous_target {
                if motion_transition(node, property).is_none() {
                    motions.remove(*property);
                }
                continue;
            }
            let running = motions.remove(*property);
            let current = running
                .as_ref()
                .map(|track| track.current.clone())
                .or(previous_target)
                .or_else(|| match *property {
                    "width" if previous.rect.width().is_finite() => {
                        Some(vec![previous.rect.width() as f32])
                    }
                    "height" if previous.rect.height().is_finite() => {
                        Some(vec![previous.rect.height() as f32])
                    }
                    "opacity" | "visibility" => Some(vec![1.0]),
                    "radius" => Some(vec![0.0; 4]),
                    _ => None,
                });
            let (Some(from), Some(to), Some(config)) =
                (current, target, motion_transition(node, property))
            else {
                continue;
            };
            let track = match running.filter(|track| track.repeat.is_none()) {
                Some(running) => {
                    MotionTrack::retarget(&running, property, to.clone(), now_ms, config, false)
                        .or_else(|| running.arrived(&to, now_ms))
                }
                None => MotionTrack::new(property, from, to, now_ms, config, false),
            };
            if let Some(track) = track {
                motions.insert((*property).to_string(), track);
            }
        } else {
            let motion_from = node.extra().motion_from.as_deref();
            let from = if *property == "transform" {
                // Unset fields of a from-transform take the target's (its origin, mostly).
                motion_from
                    .and_then(|from| match &from.transform {
                        Some(crate::protocol::MotionTransform::Fields(from)) => Some(from),
                        _ => None,
                    })
                    .map(|from| {
                        let own = visual_value(node, StyleKey::Transform, base);
                        transform_vector_with(|key| {
                            match crate::protocol::MotionFrom::transform_field(from, key) {
                                Some(value) => value,
                                None => own.field(key)?.as_f64(),
                            }
                        })
                    })
            } else {
                None
            };
            let from = from.or_else(|| {
                motion_from
                    .and_then(|from| from.number(property))
                    .map(|value| value as f32)
                    .filter(|value| value.is_finite())
                    .map(|value| {
                        if *property == "radius" {
                            vec![value; 4]
                        } else {
                            vec![value]
                        }
                    })
            });
            let (Some(from), Some(to), Some(config)) =
                (from, target, motion_transition(node, property))
            else {
                continue;
            };
            if let Some(track) = MotionTrack::new(property, from, to, now_ms, config, false) {
                motions.insert((*property).to_string(), track);
            }
        }
    }
    animation_tracks(node, previous, now_ms, &mut motions);
    motions
}
struct HighlightMatchCache {
    content: String,
    query: String,
    ranges: Vec<crate::protocol::TextHighlightRange>,
    case_sensitive: bool,
    whole_word: bool,
    matches: Vec<Range<usize>>,
}

const CARET_BLINK_MS: f64 = 530.0;
const CARET_BLINK_IDLE_MS: f64 = 10_000.0;
const EDIT_HISTORY_LIMIT: usize = 200;
const EDIT_COALESCE_MS: f64 = 1_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    Insert,
    Delete,
    Other,
}

/// An undo or redo step, as the change from the field's value to the step's: `text` in place of
/// the `len` bytes at `start`, then the caret and selection anchor the step restores.
#[derive(Clone, Debug)]
struct EditStep {
    start: usize,
    len: usize,
    text: String,
    caret: usize,
    anchor: Option<usize>,
}

impl EditStep {
    /// The step from `after` back to `before`.
    fn between(after: &str, before: &str, caret: usize, anchor: Option<usize>) -> Self {
        let (start, after_end, before_end) = edit_span(after, before);
        Self {
            start,
            len: after_end - start,
            text: before[start..before_end].to_owned(),
            caret,
            anchor,
        }
    }

    /// The value the step makes of `value`.
    fn apply(&self, value: &str) -> String {
        let mut out = String::with_capacity(value.len() - self.len + self.text.len());
        out.push_str(&value[..self.start]);
        out.push_str(&self.text);
        out.push_str(&value[self.start + self.len..]);
        out
    }

    /// Whether the step makes `target` of `value`.
    fn reaches(&self, value: &str, target: &str) -> bool {
        let (value, target) = (value.as_bytes(), target.as_bytes());
        value.len() - self.len + self.text.len() == target.len()
            && target.starts_with(&value[..self.start])
            && target[self.start..].starts_with(self.text.as_bytes())
            && target.ends_with(&value[self.start + self.len..])
    }

    /// The step back to where this one started, taken from `before`, the value an edit
    /// changed to `after`: coalesced typing keeps one step for the whole run.
    fn extend(&mut self, before: &str, after: &str) {
        let (start, before_end, after_end) = edit_span(before, after);
        let low = self.start.min(start);
        let high = (self.start + self.len).max(before_end);
        let mut text = String::with_capacity(high - low - self.len + self.text.len());
        text.push_str(&before[low..self.start]);
        text.push_str(&self.text);
        text.push_str(&before[self.start + self.len..high]);
        self.start = low;
        self.len = high + after_end - before_end - low;
        self.text = text;
    }
}

#[derive(Default)]
struct EditHistory {
    undo: Vec<EditStep>,
    redo: Vec<EditStep>,
    value: Option<String>,
    last_kind: Option<EditKind>,
    last_ms: f64,
}

pub struct Tree {
    pub root: String,
    pub entries: Entries,
    /// Every node in document order (`order`), dropped when the structure changes.
    order: std::cell::OnceCell<Vec<NodeKey>>,
    /// The nodes with each `NodeFlags` fact.
    index: NodeIndex,
    /// The index changed since `refresh_stacking`.
    stacking_stale: bool,
    pub(crate) layout: TaffyTree<NodeKey>,
    pub text: TextEngine,
    pub(crate) highlight_ranges: HashMap<String, Vec<TextPaintHighlight>>,
    highlight_counts: HashMap<String, usize>,
    highlight_count_queries: HashMap<String, (String, bool, bool)>,
    highlight_focus: HashMap<String, (String, usize, String, usize)>,
    highlight_match_cache: HashMap<String, HighlightMatchCache>,
    #[cfg(test)]
    pub highlight_searches: u64,
    highlight_dirty: bool,
    /// Set by the window's frame loop: a layout may then leave text changes inside offscreen
    /// layout boundaries to `finish_deferred_layout`, run once the frame is presented.
    pub(crate) defer_offscreen: bool,
    /// Those boundaries, and the texts inside them still to shape and lay out.
    pub(crate) deferred_boundaries: Vec<NodeKey>,
    pub(crate) deferred_texts: HashSet<NodeKey>,
    /// Layout styles nodes share (`shared_layout_style`).
    layout_styles: LayoutStyles,
    /// `TextEngine::shapes` when offscreen layouts were last dropped (`evict_offscreen_texts`).
    shapes_at_eviction: u64,
    /// `width_independent` by id while one layout pass asks it for every row of a list.
    width_independent_memo: std::cell::RefCell<Option<HashMap<NodeKey, bool>>>,
    images: image_cache::ImageCache,
    /// Local images decoding on worker threads (`plan_images`).
    image_loader: image_decode::LocalLoader,
    /// The bytes of encoded images nodes carry, until they are decoded.
    image_sources: HashMap<String, Arc<[u8]>>,
    /// Markdown and code too large to parse with the update (`rich_async`).
    rich_worker: rich::worker::Worker,
    rich_pending: HashMap<String, rich_async::RichPending>,
    rich_generation: u64,
    /// Scroll requests to apply once more when the rich results they wait for land, with the
    /// scroll each reached and those nodes (`hold_rich_scrolls`).
    rich_scrolls: Vec<rich_async::HeldScroll>,
    /// Leading `scroll_requests` that `collect_rich` queued again: not held again.
    rich_rescrolls: usize,
    /// Rich results landed since the runtime last asked (`take_rich_landed`).
    rich_landed: bool,
    /// Image nodes, for the planner (stale ids drop out there).
    image_ids: HashSet<String>,
    /// Keys the last plan saw on screen.
    image_visible: HashSet<String>,
    /// Keys the last paint drew without pixels.
    images_painted_missing: HashSet<String>,
    /// Device size images were last drawn at when larger than decoded (`painted_with_pixels`).
    image_drawn: HashMap<String, image_decode::DecodeTarget>,
    /// Keys of animated images (GIF, APNG or WebP of two frames or more), from their decodes,
    /// and how long their first frame shows.
    animated_images: HashMap<String, f64>,
    /// The animated images the last paint showed playing or paused, by node id.
    image_animations: HashMap<String, image_animations::ImageAnimation>,
    /// The source each `report_load` image node last reported `imageLoad` for, by node id.
    image_loads: HashMap<String, String>,
    /// The window cannot be seen (covered by others, minimized): animated images hold their frame.
    image_animations_unseen: bool,
    /// Seen again since the last tick: the frames due show from then.
    image_animations_seen_again: bool,
    /// The current picture of each `<video>`, by node id (set by the runtime).
    video_frames: HashMap<String, crate::video::VideoFrame>,
    /// Device pixels each `<video>` picture covered in the last paint.
    video_display: HashMap<String, (u32, u32)>,
    /// `<video>`s the last paint drew (culled ones are absent): a new picture of
    /// any other one waits for the next paint instead of causing one.
    video_painted: HashSet<String>,
    /// `<surface>` pictures presented as frames, by node id.
    surface_frames: HashMap<String, (ImageData, bool)>,
    /// `<surface>`s the last paint drew (culled ones are absent): their producers' frame
    /// requests come due, the others' wait.
    surface_painted: HashSet<String>,
    /// `<scene>` pictures (src/scene3d.rs), by node id: each fills its box.
    scene_frames: HashMap<String, ImageData>,
    /// Keys whose decoded pixels were dropped because a GPU texture holds them.
    released_images: HashSet<String>,
    /// Local image keys that failed to load: an unchanged node showing one is not read
    /// (nor reported) again every render; a new node or a changed source tries again.
    failed_images: HashSet<String>,
    /// Smooth `scrollToItem` requests in flight, by list id.
    scroll_animations: HashMap<String, ScrollAnimation>,
    /// `scrollTo` requests, applied after the next layout: (id, x, y, smooth).
    scroll_requests: Vec<rich_async::ScrollRequest>,
    /// The grid row a key went to, until an update mounts it (`rove_grid`).
    pending_roving: Option<PendingRoving>,
    /// The type-ahead string being typed in a collection (`collection::type_ahead`).
    type_ahead: Option<collection::TypeAhead>,
    /// The scroll areas a pixel-scroll gesture (a swipe and its fling) moves, per axis, fixed
    /// by its first event: content sliding under a still finger never takes the scroll over.
    pub(crate) wheel_latch: Option<[Option<String>; 2]>,
    wheel_latch_at: Option<std::time::Instant>,
    /// The axes along which the gesture moved its `wheel_latch` area: the other one's area (the
    /// board around a feed a vertical swipe moves) is latched for a turn the gesture never takes.
    wheel_moved: [bool; 2],
    /// The areas the gesture moves that a `scrollTo` moved since the gesture last did: its
    /// fling stops before its next step, which would carry them on from where the program put
    /// them (`take_fling_taken`).
    fling_taken: Vec<String>,
    overscroll: overscroll::State,
    /// Remote (`http(s)://`) image sources that failed.
    remote_images: HashMap<String, RemoteImageState>,
    /// Shell icon frames to render on the image workers since the last call.
    remote_requests: Vec<String>,
    /// The remote images wanted, when that changed since the runtime last took it.
    remote_wanted: Option<Vec<RemoteJob>>,
    remote_last: Vec<RemoteJob>,
    /// Remote images the paint running drew without pixels, in the order drawn.
    remote_painted: Vec<RemoteJob>,
    /// Told each remote image source a node takes up: the host readies its connection.
    remote_image_named: fn(&str),
    /// Shell icon frames of the size an `.exe`/`.dll`/`.lnk` image is drawn at, per source.
    #[cfg(target_os = "windows")]
    icon_frames: IconFrames,
    /// Prune generation each cached image was last shown in.
    image_last_used: HashMap<String, u64>,
    image_generation: u64,
    svgs: HashMap<String, crate::svg::SvgScene>,
    /// SVG images (by cache key) whose look follows the node's colour or the window's scheme.
    svg_images: HashMap<String, crate::svg::SvgScene>,
    /// The window's colour scheme is dark (`prefers-color-scheme` in SVGs).
    dark_scheme: bool,
    /// Counts frames that draw SVGs: a variant of one drawn in this frame is kept.
    svg_frame: u64,
    canvases: canvas_nodes::Canvases,
    virtual_measurements: HashMap<String, HashMap<String, f64>>,
    pending_layout_events: Vec<Event>,
    /// A scroll moved content under the resting pointer: the next frame hovers what is under
    /// it now, as a browser does, not what was.
    hover_after_scroll: bool,
    /// Hover was hit-tested again after a scroll (`take_hover_scrolled`).
    hover_scrolled: bool,
    /// The pointer hovers what it rests on (a mouse); a finger placed for a scroll does not.
    pointer_hovers: bool,
    /// Last inner size sent for each node with `reportSize`.
    reported_sizes: HashMap<String, (f64, f64, f64, f64)>,
    /// Last `pointerMove` sent to each node under the pointer that asked for it: node and position.
    last_pointer_report: Vec<(String, f64, f64)>,
    /// The node holding pointer capture (DOM `setPointerCapture`): it alone gets `pointerMove`,
    /// wherever the pointer goes, until it releases it.
    pointer_capture: Option<String>,
    pending_interaction_events: Vec<Event>,
    pending_motion_events: Vec<Event>,
    /// Nodes with a `motionWait` not answered yet.
    motion_waits: HashSet<String>,
    /// The node a filtered subtree is being rasterized for (painted unfiltered inside).
    filtering: Option<String>,
    /// Filtered subtrees as drawn last: pixel hash and image (same image, no upload).
    pub(crate) filter_images: HashMap<String, (u64, ImageData)>,
    motion_time_ms: f64,
    /// Interval of the animation clock; 60 Hz unless `app.setMaxFps` changes it.
    motion_frame_ms: f64,
    caret_activity_ms: f64,
    edit_history: HashMap<String, EditHistory>,
    /// Each text field's count of the user's edits (`TextValue::edits`).
    edits: HashMap<String, u32>,
    /// The edit menu of text fields and selectable text, from the first one asked for on.
    edit_menu: Option<Box<edit_menu::EditMenuState>>,
    /// The popup menu the app opened, while the tree draws it (`popup_menu`).
    popup_menu: Option<Box<popup_menu::PopupMenu>>,
    /// Popup menus closed and what each closed with, for the host to answer.
    popup_choices: Vec<(String, Option<crate::menu::MenuCommand>)>,
    /// The button of a press the popup menu took: its release is the menu's too.
    popup_swallow: Option<i64>,
    /// The handles and toolbar of text a finger pressed (`touch_select`).
    touch_select: Option<Box<touch_select::TouchSelect>>,
    /// Whether the clipboard holds text (the edit menu's Paste), as the host reads it.
    clipboard_has_text: fn() -> bool,
    frame_overlay: Option<VecDeque<f32>>,
    virtual_focus: Option<(String, String)>,
    stacking: HashMap<NodeKey, f32>,
    /// Parents whose children differ in stacking order; hit testing sorts
    /// only these, so wide flat containers are walked without a sort.
    stacked_parents: HashSet<NodeKey>,
    /// Boxes with a child that sets `order`: CSS paints a flex or grid container's items in it.
    ordered_parents: HashSet<NodeKey>,
    /// Parents of sticky boxes, and their positioned children with no `zIndex` (sticky,
    /// absolute) in document order: CSS paints those over the other children, in tree order.
    sticky_layers: HashMap<NodeKey, Vec<NodeKey>>,
    /// Every child `sticky_layers` holds.
    layered: HashSet<NodeKey>,
    /// Top-level portal roots in ascending stacking order.
    portal_order: Vec<String>,
    /// Nodes with a `transform` in their base or state styles.
    transformed: HashSet<String>,
    /// Ids with a `spin` style: rotated by the clock, so they need a frame every tick.
    spinning: HashSet<String>,
    /// Spinners the last paint handed to the system compositor (`compose_spin`): they turn
    /// with no frames from the app. The paint running gathers its own.
    composed_spins: HashSet<String>,
    composed_spins_now: HashSet<String>,
    /// Spinners the last paint showed (not hidden, culled or removed): only they need frames.
    spins_shown: HashSet<String>,
    spins_shown_now: HashSet<String>,
    /// Each composed spinner's unturned pixels, with the paint hash they are of.
    spin_images: HashMap<String, (u64, ImageData)>,
    /// The spinner being painted for its layer (painted unturned, not composed again).
    spin_compositing: Option<String>,
    /// The display's refresh interval: spinners the compositor cannot turn repaint at it.
    display_frame_ms: f64,
    /// Text nodes with a clickable inline run (`text_run_at_pointer`).
    run_texts: HashSet<String>,
    /// Nodes holding something that reads its own box apart from painting and hit testing
    /// (`pins_layout`), and their ancestors: never left out of a layout.
    layout_pinned: HashSet<String>,
    /// Entries changed since their layout (a layout, structure or measure flag set, or new):
    /// layouts visit these instead of every entry. May hold ids since cleaned or removed.
    dirty_entries: HashSet<NodeKey>,
    /// Entries removed since the last frame, with their layout nodes (detached): freeing a
    /// list's worth of them would hold up the update that removed them.
    #[expect(clippy::vec_box, reason = "removed entries are not moved")]
    retired_entries: Vec<Box<Entry>>,
    /// Removed entries a frame has gone past, freed a slice at a time between events
    /// (`release_retired_slice`): freeing ten thousand rows at once held input back for tens
    /// of milliseconds.
    #[expect(clippy::vec_box, reason = "removed entries are not moved")]
    releasing: Vec<Box<Entry>>,
    /// Entries made since the last slice: over the bound, a slice frees at least as many.
    made: usize,
    /// The window loop frees removed entries in slices (it retires frames, `retire_frame`).
    sliced: bool,
    /// How many removed entries may wait before the bound acts (`RETIRED_MAX`; tests set their
    /// own).
    pub(crate) retired_max: usize,
    /// Removed texts whose text engine state is still to drop, with their kind.
    text_forget: HashMap<NodeKey, NodeKind>,
    /// Subtrees the last whole layout left as they were (`defer_offscreen_subtrees`), and when.
    pub(crate) deferred_subtrees: Vec<NodeKey>,
    pub(crate) deferred_subtrees_at: Option<std::time::Instant>,
    /// Since when the whole layouts of a resize have left subtrees out without a break
    /// (`MAX_DEFERRAL`).
    pub(crate) deferring_since: Option<std::time::Instant>,
    /// While a whole layout builds: the new subtrees it builds under nodes laid out before
    /// (`defer_new_subtrees`).
    created_subtrees: Option<Vec<NodeKey>>,
    /// Since the last whole layout, boxes may no longer be what its `positions` would make of
    /// them: a node changed what places it or how far it paints without a layout, a subtree
    /// was placed without its ancestors' bounds made exact (`grow_bounds_from`,
    /// `move_placed_nodes`), or the tree started reading boxes. A tree reading boxes, whose
    /// every layout used to be a whole one, lays out whole then (`compute_within_boundaries`).
    pub(super) positions_stale: bool,
    window_chrome_suppressed: bool,
    /// The window is full screen: `TitleBar` nodes take no room, as the system caption does not.
    window_fullscreen: bool,
    /// Where the root sits in the window and its size (Android: inside the system bars).
    pub viewport: (f32, f32, f32, f32),
    /// The monitor's work area in root coordinates, where a platform that draws popups past the
    /// window (`popup::beyond_root`) gives anchored overlays room; `None` keeps them in the root.
    overlay_area: Option<BoxRect>,
    pub dirty: Dirty,
    pub hovered: Option<String>,
    /// Every node under the pointer that has a `hover` style, ancestors
    /// included, as CSS `:hover` does. `hovered` stays the interactive target.
    hover_styled: Vec<String>,
    /// Nodes with a `groupHover` style under a hovered ancestor marked `group`.
    group_hovered: Vec<String>,
    /// The window is the active one; `inactive` styles apply while it is not.
    window_focused: bool,
    /// Ids holding hover/active/focus at the last state-transition sync.
    visual_snapshot_ids: Vec<String>,
    /// Extra ids to re-check at the next sync (e.g. `disabled` changed).
    state_candidates: Vec<String>,
    /// Nodes inside a disabled node that dims them (`NodeFlags::DIMS`): they take their own
    /// `disabled` look. Kept by `refresh_blocked_subtrees`.
    dimmed: HashSet<NodeKey>,
    /// Inert nodes and everything inside them.
    inert_keys: HashSet<NodeKey>,
    /// A dimming (`NodeFlags::DIMS`) or inert node, or the tree's shape, changed since `dimmed`
    /// and `inert_keys` were worked out.
    blocked_dirty: bool,
    /// The focused node at the last `sync_focus_within`, and the `report_focus_within` nodes
    /// holding it then, innermost first.
    focus_within: (Option<String>, Vec<String>),
    /// Textarea, caret, x and value of the last Up/Down move (the goal column).
    /// Any other caret change clears it, as browsers do: keys, typing, clicks,
    /// focus and blur, IME, undo, assistive-technology edits and selections, and
    /// app-driven value updates (the stored value must still match).
    vertical_goal: Option<(String, usize, f32, String)>,
    /// Ids whose entry holds at least one motion track, so frame and
    /// pointer ticks visit only animating nodes instead of the whole tree.
    animating: HashSet<String>,
    /// `layout` nodes the last layouts gave a new box, with the box they had (`positions`).
    layout_moves: Vec<(NodeKey, BoxRect)>,
    /// `layout` nodes an update moved to another parent, with where their box then showed
    /// (`shown_box`): their move starts there (`animate_layout_moves`).
    reparented_shown: HashMap<NodeKey, BoxRect>,
    /// The window size the last moves of `layout` nodes were animated at: a new size moves
    /// them without animating.
    layout_motion_size: Option<(f32, f32)>,
    /// When (on the motion clock) the first update since the last layout came: the moves of
    /// `layout` nodes that layout finds are that update's and start then. None: the moves are
    /// no update's (a transition, a font, a resize) and start no animation.
    layout_update_ms: Option<f64>,
    /// Nodes with a running `layout` track and their ancestors: their bounds miss where it
    /// paints, so culling and hit tests do not go by them (`refresh_layout_hosts`).
    layout_hosts: HashSet<NodeKey>,
    /// A change removed or moved one of `layout_hosts` or dropped a `layout` track with its
    /// prop: they are found again once it is through (`recheck_layout_hosts`).
    layout_hosts_stale: bool,
    pub focused: Option<String>,
    /// The scroll area `navigateFocus` left focus on, though it takes none itself: one showing
    /// no control, as an Android ScrollView takes focus (`move_focus_toward`).
    focus_stop: Option<String>,
    /// The node that had focus before it went, for the keys that scroll with nothing focused.
    last_focused: Option<String>,
    /// The text field focus last moved from to another node or out of the window, with its
    /// caret and anchor: an Edit menu item that took the focus acts on it (`restore_left_field`).
    left_field: Option<(String, usize, Option<usize>)>,
    /// `last_focused` is what remains of a focused node that went away (not a blur or a press
    /// elsewhere): keys keep scrolling there, wherever the pointer is, as Chromium's focus
    /// navigation starting point stays where a removed focused node was.
    focus_gone: bool,
    /// A variable virtual list End took to its end, and the offset it left it at: it stays at
    /// its end as the rows there are rendered and come out taller or shorter than estimated
    /// (`restore_virtual_anchors`), unless scrolled away from there meanwhile.
    key_end: Option<(String, f64)>,
    pub(crate) focus_visible: bool,
    pressed: Option<String>,
    long_press: long_press::LongPress,
    /// Element pointer events and click counting (`press`).
    press: press::PressState,
    pressed_link: Option<(String, String)>,
    /// The node a pinch in progress reports to, and its scale so far.
    pinch_target: Option<(String, f64)>,
    pressed_diff_row: Option<(String, usize)>,
    scroll_drag: Option<ScrollDrag>,
    pointer_drag: Option<PointerDrag>,
    /// A drag from another app (or out of this one) over the window.
    system_drag: Option<system_drag::SystemDrag>,
    /// The clock time a drag at a scroll area's edge last scrolled it (`advance_auto_scroll`).
    auto_scroll_at: Option<f64>,
    /// A splitter's press: the pointer along its axis and its value then (`splitter_from_pointer`).
    splitter_grab: Option<(f64, f64)>,
    /// A node a tap left `:active` while it is shown (`linger_active`).
    active_linger: Option<String>,
    press_groups: PressGroups,
    /// The `press_groups` generation, which of its groups showed, and their members, at the last
    /// state-transition sync.
    synced_group_active: (u64, [bool; 2], Vec<String>),
    drag_threshold: f64,
    pub mouse: (f64, f64),
    /// Where the pointer left the window, (-1, -1) before it first did.
    pointer_left_at: (f64, f64),
    caret: usize,
    selection_anchor: Option<usize>,
    text_dragging: bool,
    static_selection: Option<StaticTextSelection>,
    static_text_dragging: bool,
    /// The focused field's handle, anchor and caret its last `selectionChange` reported.
    reported_selection: Option<(NodeKey, usize, usize)>,
    /// The selection the PRIMARY selection last took its text from (`take_primary_selection`).
    primary_mark: Option<text_api::SelectionMark>,
    ime: Option<ImeComposition>,
    /// The text client the IME composes in and the composition it shows (`text_client.rs`).
    client_composition: Option<(String, String)>,
    /// Keys held down that went to a text client taking raw keys: its id and the key's `code`.
    client_keys_down: Vec<(String, String)>,
    ime_blocked: Option<ImeBlock>,
    /// The commit of the composition a focus move ended (`ime_finish`), sent before that move's
    /// `blur` (`blur_events`).
    ime_ended: Vec<Event>,
    /// What `ime_finish` committed, until the IME composes again, a key goes down or the next
    /// commit: a Wayland IME commits what it held on its reset, after focus moved, into
    /// whichever field has it. Only where that happens (`ime_reset_commits`): elsewhere a
    /// keyboard's direct commit of the same text (Android's Gboard) is the user's.
    ime_finished: Option<String>,
    /// The window's IME commits what it held when it is reset (Wayland).
    pub(crate) ime_reset_commits: bool,
    /// `ime_finish` committed a composition the platform's IME still holds (`take_ime_discard`).
    ime_discard: bool,
    /// While `ime_finish` commits: a field that turned read-only still takes the composition
    /// it showed while editable.
    ime_finishing: bool,
    modal_focus_returns: Vec<(String, Option<String>)>,
    pub layouts: u64,
    /// The window size of the last full layout; a layout within boundaries keeps it.
    laid_out_size: Option<(f32, f32)>,
    /// Nodes whose own look changed since the last paint (a patch, a layout within
    /// boundaries). Their subtrees and ancestors paint again; every other subtree reuses what
    /// it recorded the last frame, unless `dirty.full_paint`.
    paint_changed: HashSet<NodeKey>,
    /// Half the tree or more changed since the last paint: `paint_changed` stops recording
    /// (no subtree is reused then) instead of copying every id.
    paint_changed_most: bool,
    /// While painting: nodes holding a changed one, and how many changed ancestors the
    /// node being painted has.
    paint_holds_changed: HashSet<NodeKey>,
    paint_changed_depth: usize,
    /// Nodes whose subtree only moved since the last paint, every box by the same whole
    /// pixels, or that hold nothing and moved or changed size (`move_placed_nodes`): a target
    /// that `moves_spans` adds what they painted moved (one of another size paints again, as
    /// its paint key changed), any other paints them again as changed.
    paint_moved: Vec<NodeKey>,
    /// The parents of `paint_moved`, each once.
    paint_moved_parents: Vec<NodeKey>,
    /// While painting: whether the target `moves_spans`.
    paint_moves: bool,
    /// Scroll containers whose content is painting unscrolled (`PaintTarget::scroll_begin`).
    paint_retained_scroll: usize,
    /// While painting: the box being painted is `visibility: hidden` (what it holds inherits it).
    paint_hidden: bool,
    /// Sticky boxes and how far the last paint showed them from where they are laid out.
    sticky_painted: HashMap<String, Vec2>,
    paint_reuse: bool,
    /// Per parent of a long list (`children_in_y`): whether its children lie in layout order.
    /// `positions` writing bounds, and a child's filter or transform changing, drop it.
    child_ranges: std::cell::RefCell<HashMap<NodeKey, bool>>,
    /// Tests compare `children_in_y` with walking every child, and count the lists it narrows.
    #[cfg(test)]
    pub(crate) child_ranges_off: bool,
    #[cfg(test)]
    pub(crate) child_ranges_used: std::cell::Cell<u64>,
    /// Tests compare placing subtrees side by side together (`place_in`) with placing each.
    #[cfg(test)]
    pub(crate) placement_batches_off: bool,
    /// Layouts that placed every box (`compute_layout`): tests tell them from layouts within
    /// boundaries.
    #[cfg(test)]
    pub(crate) whole_layouts: u64,
    /// What the last Vello frame recorded (`glass::paint_scene`).
    pub(crate) scene_cache: crate::glass::SceneCache,
    /// `paint_simple` for plain boxes and texts (TARVE_SIMPLE_PAINT=0 turns it off).
    pub(crate) simple_paint_enabled: bool,
    /// Whether any node is a link (`link_foreground_for`), true outside a paint.
    paint_has_links: bool,
    /// Whether any node sets `textDecoration` (true outside a paint).
    paint_has_decorations: bool,
    pub paints: u64,
    pub layout_nodes_created: u64,
    pub measure_calls: u64,
    pub painted_nodes: u64,
    pub warnings: Vec<String>,
}

/// Period in milliseconds of a node's continuous `spin` rotation, if it has one.
fn spin_period(node: &Node) -> Option<f64> {
    node.style
        .get(StyleKey::Spin)
        .and_then(StyleValue::as_f64)
        .filter(|period| period.is_finite() && *period > 0.0)
}

/// The entries a whole update starts with room for: the document's nodes on the first build,
/// none when a tree is already there (see `Tree::update`).
pub(crate) fn update_capacity(entries: usize, nodes: impl FnOnce() -> usize) -> usize {
    if entries == 0 { nodes() } else { 0 }
}

fn node_count(node: &Node) -> usize {
    1 + node.children.iter().map(node_count).sum::<usize>()
}

/// The nodes a mutation batch creates (`Tree::mutate`): each id, and whether it came inside
/// another created node; the roots; and the height of each root's subtree that has children.
#[derive(Default)]
struct CreatedNodes<'a> {
    nodes: HashMap<&'a str, bool>,
    roots: Vec<&'a str>,
    heights: HashMap<&'a str, usize>,
}

impl<'a> CreatedNodes<'a> {
    fn contains(&self, id: &str) -> bool {
        self.nodes.contains_key(id)
    }

    /// Created inside another created node, which places it.
    fn nested(&self, id: &str) -> bool {
        self.nodes.get(id).is_some_and(|nested| *nested)
    }

    /// Takes a created node and the children it carries, whose ids must all be new.
    fn add(&mut self, node: &'a Node, entries: &Entries) -> Result<(), String> {
        self.roots.push(&node.id);
        let height = self.add_subtree(node, false, entries)?;
        if height > 0 {
            self.heights.insert(&node.id, height);
        }
        Ok(())
    }

    /// The levels below `node`.
    fn add_subtree(
        &mut self,
        node: &'a Node,
        nested: bool,
        entries: &Entries,
    ) -> Result<usize, String> {
        if entries.contains_key(node.id.as_str()) || self.nodes.insert(&node.id, nested).is_some() {
            return Err(format!("Create references an existing node: {}", node.id));
        }
        let mut height = 0;
        for child in &node.children {
            height = height.max(1 + self.add_subtree(child, true, entries)?);
        }
        Ok(height)
    }
}

/// A text node with an inline run that takes clicks (`<a>`, a `<span onClick>`).
fn has_clickable_run(node: &Node) -> bool {
    node.kind == "text"
        && node
            .extra()
            .runs
            .as_ref()
            .is_some_and(|runs| runs.iter().any(|run| run.id.is_some()))
}

/// A node that reads its own box apart from painting and hit testing (size events, a virtual
/// list's measures, a native layer, a caret, a scroll offset, a portal placed by its anchor):
/// a layout never leaves it, or what holds it, as it was.
fn pins_layout(node: &Node) -> bool {
    node.extra().virtual_list.is_some()
        || node.report_size
        || node.portal
        || has_clickable_run(node)
        || matches!(
            node.kind.as_str(),
            "video"
                | "surface"
                | "scene"
                | "input"
                | "textarea"
                | "scroll"
                | "markdown"
                | "code"
                | "diff"
        )
}

/// A text's `textDecoration` lines as the box setting it draws them (`text_decoration_paint_for`):
/// `None` for what it leaves `auto` (the text colour, a thickness by font size, Tarve's own
/// underline place).
#[derive(Default)]
struct DecorationPaint {
    style: crate::text::DecorationStyle,
    color: Option<Color>,
    thickness: Option<f64>,
    offset: Option<f64>,
}

/// How far right `positions` moves what a right-to-left scroll area holds: layout lays its
/// content out from the right edge, overflowing to the left, and moved by the sideways scroll
/// range it starts at 0 as any scroll area's does, shown from its right end (`scroll_x` at
/// the range's end).
fn rtl_scroll_shift(entry: &Entry) -> f64 {
    if entry.node.kind == NodeKind::Scroll && entry.scroll_max_x > 0.0 && entry.node.rtl() {
        entry.scroll_max_x
    } else {
        0.0
    }
}

/// How `to` lies from `from` for a move `direction`: whether it is ahead that way, the gap along
/// the move, the offset of the centres across it, and whether the two overlap across it; `None`
/// for an action that is no direction.
fn lying_toward(
    direction: crate::protocol::FocusNavigation,
    from: BoxRect,
    to: BoxRect,
) -> Option<(bool, f64, f64, bool)> {
    use crate::protocol::FocusNavigation::{Down, Left, Right, Up};
    Some(match direction {
        Left => (
            (from.x1 > to.x1 || from.x0 >= to.x1) && from.x0 > to.x0,
            from.x0 - to.x1,
            from.center().y - to.center().y,
            to.y1 > from.y0 && to.y0 < from.y1,
        ),
        Right => (
            (from.x0 < to.x0 || from.x1 <= to.x0) && from.x1 < to.x1,
            to.x0 - from.x1,
            from.center().y - to.center().y,
            to.y1 > from.y0 && to.y0 < from.y1,
        ),
        Up => (
            (from.y1 > to.y1 || from.y0 >= to.y1) && from.y0 > to.y0,
            from.y0 - to.y1,
            from.center().x - to.center().x,
            to.x1 > from.x0 && to.x0 < from.x1,
        ),
        Down => (
            (from.y0 < to.y0 || from.y1 <= to.y0) && from.y1 < to.y1,
            to.y0 - from.y1,
            from.center().x - to.center().x,
            to.x1 > from.x0 && to.x0 < from.x1,
        ),
        _ => return None,
    })
}

/// Where a move `direction` starts inside `rect` with nothing in it focused, as Android's
/// FocusFinder starts it: the top left corner going down or right, else the bottom right.
fn corner(rect: BoxRect, direction: crate::protocol::FocusNavigation) -> BoxRect {
    use crate::protocol::FocusNavigation::{Down, Right};
    let (x, y) = if matches!(direction, Down | Right) {
        (rect.x0, rect.y0)
    } else {
        (rect.x1, rect.y1)
    };
    BoxRect::new(x, y, x, y)
}

/// What of `rect` shows in `clip`, if any does.
fn clip_shown(rect: BoxRect, clip: BoxRect) -> Option<BoxRect> {
    (rect.x0 < clip.x1 && clip.x0 < rect.x1 && rect.y0 < clip.y1 && clip.y0 < rect.y1)
        .then(|| rect.intersect(clip))
}

/// What a `navigateFocus` direction moves among, as `Tree::focus_scan` found it, each node by
/// its handle and its place in document order.
struct FocusScan {
    focused: Option<NodeKey>,
    /// The roving group of the focused node.
    focused_group: Option<NodeKey>,
    /// The nodes that take focus, but those a virtual list parks.
    takers: Vec<Taker>,
    /// The scroll areas with room to scroll that hold no focused node and take no focus.
    areas: Vec<Area>,
    /// The focused node and the nodes holding it, from the root down.
    around: Vec<Around>,
}

struct Taker {
    key: NodeKey,
    at: usize,
    group: Option<NodeKey>,
    /// Selected or checked: what Tab goes to of its group.
    chosen: bool,
    /// What of it shows, but for the clipping boxes holding the focused node.
    shown: Option<BoxRect>,
}

struct Area {
    key: NodeKey,
    at: usize,
    /// What of it shows, but for the clipping boxes holding the focused node.
    rect: BoxRect,
    /// It holds a node taking focus that shows.
    holds: bool,
}

struct Around {
    key: NodeKey,
    at: usize,
    /// The place past its last descendant.
    end: usize,
    /// What of it shows.
    shown: Option<BoxRect>,
}

impl FocusScan {
    /// `key`'s entry in `around`, if it is the focused node or holds it.
    fn around(&self, key: NodeKey) -> Option<&Around> {
        self.around.iter().find(|around| around.key == key)
    }
    /// Each node a direction may move focus to, with its place in document order and what of
    /// it shows, in that order: those of the Tab order but the focused one (`focus_order`; a
    /// group's members that show in place of the one Tab goes to when that one does not), and
    /// each area showing no node that takes focus, which takes focus as an Android ScrollView
    /// with nothing focusable in view does.
    fn candidates(&self) -> Vec<(NodeKey, usize, BoxRect)> {
        // The member Tab goes to of each group: the focused one, else the last chosen, else the first.
        let mut tab_member = HashMap::<NodeKey, NodeKey>::default();
        for taker in &self.takers {
            if let Some(group) = taker.group {
                let member = tab_member.entry(group).or_insert(taker.key);
                if taker.chosen {
                    *member = taker.key;
                }
            }
        }
        if let (Some(focused), Some(group)) = (self.focused, self.focused_group)
            && let Some(member) = tab_member.get_mut(&group)
        {
            *member = focused;
        }
        let shown_groups: HashSet<NodeKey> = self
            .takers
            .iter()
            .filter(|taker| {
                Some(taker.key) != self.focused
                    && taker.shown.is_some()
                    && taker
                        .group
                        .is_some_and(|group| tab_member[&group] == taker.key)
            })
            .filter_map(|taker| taker.group)
            .collect();
        let takers = self
            .takers
            .iter()
            .filter(|taker| {
                Some(taker.key) != self.focused
                    && taker.group.is_none_or(|group| {
                        tab_member[&group] == taker.key || !shown_groups.contains(&group)
                    })
            })
            .filter_map(|taker| Some((taker.key, taker.at, taker.shown?)));
        let areas = self
            .areas
            .iter()
            .filter(|area| !area.holds)
            .map(|area| (area.key, area.at, area.rect));
        let mut candidates: Vec<_> = takers.chain(areas).collect();
        candidates.sort_unstable_by_key(|&(_, at, _)| at);
        candidates
    }
}

/// Of `candidates`, the one nearest `direction` from `from` that `area` holds, of what of it
/// shows in `view`.
fn nearest_in(
    candidates: &[(NodeKey, usize, BoxRect)],
    area: &Around,
    view: BoxRect,
    from: BoxRect,
    direction: crate::protocol::FocusNavigation,
) -> Option<NodeKey> {
    let shown = candidates.iter().filter_map(|&(key, at, rect)| {
        (area.at < at && at < area.end)
            .then(|| clip_shown(rect, view))
            .flatten()
            .map(|rect| (key, rect))
    });
    nearest_toward(from, shown, direction)
}

/// Of `candidates` (each with its box on screen), the one nearest `direction` from box `from`,
/// as Android's FocusFinder picks it: one overlapping `from` across the move first, then the
/// smallest 13·along² + across² of the gap along the move and the offset of the centres
/// across it.
fn nearest_toward<T>(
    from: BoxRect,
    candidates: impl IntoIterator<Item = (T, BoxRect)>,
    direction: crate::protocol::FocusNavigation,
) -> Option<T> {
    let mut best: Option<((bool, f64), T)> = None;
    for (id, to) in candidates {
        if to.width() <= 0.0 && to.height() <= 0.0 {
            continue;
        }
        let Some((true, gap, across, overlaps)) = lying_toward(direction, from, to) else {
            continue;
        };
        let gap = gap.max(0.0);
        let rank = (!overlaps, 13.0 * gap * gap + across * across);
        if best.as_ref().is_none_or(|(best, _)| rank < *best) {
            best = Some((rank, id));
        }
    }
    best.map(|(_, id)| id)
}

/// Left for Right and Right for Left: the key a right-to-left row means by `key`.
fn mirrored_arrow(key: &str) -> &str {
    match key {
        "ArrowLeft" => "ArrowRight",
        "ArrowRight" => "ArrowLeft",
        _ => key,
    }
}

/// A textarea's text width and visible height inside its padding and border.
fn textarea_viewport(node: &Node, rect: BoxRect) -> (f32, f64) {
    let pad = node.insets(StyleKey::Padding);
    let border = node.insets(StyleKey::BorderWidth);
    let width = (rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
    let height = (rect.height() - (pad[0] + pad[2] + border[0] + border[2]) as f64).max(0.0);
    (width, height)
}

/// Where a `TextArea` that keeps its lines whole scrolls sideways, in its text's coordinates:
/// its content box `[0, width]` and its lines past it. Left-to-right lines that start in it
/// reach their longest line and the caret after it (as an `Input`'s); right-to-left ones
/// overflow on the left, with a pixel for the caret after a line that overflows on the right.
fn textarea_line_extent(
    text: &mut crate::text::TextEngine,
    key: NodeKey,
    width: f32,
) -> (f64, f64) {
    let (low, high) = text.line_extent(key, Some(width));
    if low >= 0.0 && !text.is_rtl(key) {
        let longest = f64::from(text.measure(key, Some(width)).0);
        return (0.0, (longest + 1.0).max(f64::from(width)));
    }
    let width = f64::from(width);
    let high = f64::from(high);
    (
        f64::from(low),
        if high > width { high + 1.0 } else { width },
    )
}

fn is_link(node: &Node) -> bool {
    node.extra()
        .control
        .as_ref()
        .is_some_and(|control| control.role == "link")
}

/// What the tree keeps an index of for a node (`NodeIndex`): passes over those visit the
/// nodes that have them, not the whole tree.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
struct NodeFlags {
    bits: u32,
    /// `zIndex` (its bits), 0 for none.
    z_index: u32,
}

impl NodeFlags {
    const SPIN: u32 = 1;
    const TRANSFORM: u32 = 1 << 1;
    const RUN: u32 = 1 << 2;
    const LINK: u32 = 1 << 3;
    const DECORATION: u32 = 1 << 4;
    const PIN: u32 = 1 << 5;
    const VIRTUAL_LIST: u32 = 1 << 6;
    const REPORT_SIZE: u32 = 1 << 7;
    const HIGHLIGHT: u32 = 1 << 8;
    const PORTAL: u32 = 1 << 9;
    const MODAL: u32 = 1 << 10;
    const DISMISS: u32 = 1 << 11;
    const SURFACE: u32 = 1 << 12;
    const REPORT_POINTER: u32 = 1 << 13;
    const GROUP_HOVER: u32 = 1 << 14;
    const SCENE: u32 = 1 << 15;
    const REPORT_PRESS: u32 = 1 << 16;
    const DOUBLE_CLICK: u32 = 1 << 17;
    const REPORT_WHEEL: u32 = 1 << 18;
    /// A disabled container (no control: a control draws what it holds itself), and what it
    /// holds takes its `disabled` look (`Tree::dimmed`).
    const DIMS: u32 = 1 << 19;
    const INERT: u32 = 1 << 20;
    const FOCUS_WITHIN: u32 = 1 << 21;
    const DATA_DROP: u32 = 1 << 22;
    /// Its moves between layouts animate (`layout`): `positions` notes them.
    const LAYOUT: u32 = 1 << 23;
    /// An `inactive` style that changes the box's own paint (a selection colour alone shows
    /// only under a selection, which repaints when the window's focus changes).
    const INACTIVE: u32 = 1 << 24;
    /// `visibility` in its style or a state style (`Tree::own_hidden`).
    const VISIBILITY: u32 = 1 << 25;
    /// `position: sticky` (`Tree::sticky_shift`).
    const STICKY: u32 = 1 << 26;
    /// A CSS `order` other than 0 (`Tree::ordered_parents`).
    const ORDERED: u32 = 1 << 27;
    /// A maximize button (`windowAction: "toggleMaximize"`, `Tree::maximize_button_rect`).
    const MAXIMIZE: u32 = 1 << 28;
    const GROUP_ACTIVE: u32 = 1 << 29;
    /// A colour reads `currentcolor` beyond a plain foreground (`Tree::resolve_current_colours`).
    const CURRENT_COLOR: u32 = 1 << 30;

    fn of(node: &Node) -> Self {
        use crate::protocol::StyleKey;
        use crate::protocol::pointer_handlers;
        use crate::protocol::schema::STATE_STYLE_KEYS;
        let spinning = spin_period(node).is_some();
        let sticky = node.style.at(StyleKey::Position).is_str("sticky");
        let transformed = node.style.contains(StyleKey::Transform)
            || node.style.contains(StyleKey::TransformMatrix)
            || spinning
            || STATE_STYLE_KEYS.iter().any(|state| {
                node.style
                    .get(*state)
                    .and_then(StyleValue::as_style)
                    .is_some_and(|style| style.contains(StyleKey::Transform))
            });
        let bits = [
            (spinning, Self::SPIN),
            (transformed, Self::TRANSFORM),
            (has_clickable_run(node), Self::RUN),
            (is_link(node), Self::LINK),
            (
                style_sets_anywhere(node, StyleKey::TextDecoration),
                Self::DECORATION,
            ),
            (pins_layout(node), Self::PIN),
            (node.extra().virtual_list.is_some(), Self::VIRTUAL_LIST),
            (node.report_size, Self::REPORT_SIZE),
            (node.extra().highlight.is_some(), Self::HIGHLIGHT),
            (node.portal, Self::PORTAL),
            (node.modal, Self::MODAL),
            (node.dismiss_on_outside, Self::DISMISS),
            (node.kind == NodeKind::Surface, Self::SURFACE),
            (node.kind == NodeKind::Scene, Self::SCENE),
            (node.report_pointer, Self::REPORT_POINTER),
            (
                node.style.at(StyleKey::GroupHover).is_object(),
                Self::GROUP_HOVER,
            ),
            (
                node.style.at(StyleKey::GroupActive).is_object(),
                Self::GROUP_ACTIVE,
            ),
            (
                node.pointer_handlers & pointer_handlers::PRESS != 0,
                Self::REPORT_PRESS,
            ),
            (
                node.pointer_handlers & pointer_handlers::DOUBLE_CLICK != 0,
                Self::DOUBLE_CLICK,
            ),
            (
                node.pointer_handlers & pointer_handlers::WHEEL != 0,
                Self::REPORT_WHEEL,
            ),
            (
                node.disabled && !node.disable_auto_dimming && !node.is_control(),
                Self::DIMS,
            ),
            (node.inert, Self::INERT),
            (node.report_focus_within, Self::FOCUS_WITHIN),
            (node.extra().data_drop_target, Self::DATA_DROP),
            (node.extra().layout, Self::LAYOUT),
            (
                node.style
                    .get(StyleKey::Inactive)
                    .and_then(StyleValue::as_style)
                    .is_some_and(|style| {
                        style
                            .keys()
                            .iter()
                            .any(|key| key != StyleKey::SelectionColor)
                    }),
                Self::INACTIVE,
            ),
            (
                style_sets_anywhere(node, StyleKey::Visibility),
                Self::VISIBILITY,
            ),
            (sticky, Self::STICKY),
            (css_layout::css_order(node) != 0, Self::ORDERED),
            (
                node.extra().window_action == "toggleMaximize",
                Self::MAXIMIZE,
            ),
            (node.style.reads_current_color(), Self::CURRENT_COLOR),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(0, |bits, (_, bit)| bits | bit);
        let z_index = node
            .style
            .get(StyleKey::ZIndex)
            .and_then(StyleValue::as_f64)
            .map(|n| n as f32)
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        Self {
            bits,
            z_index: if z_index == 0.0 { 0 } else { z_index.to_bits() },
        }
    }
}

/// The nodes with each of the `NodeFlags` (`spinning`, `transformed` and `run_texts` are
/// the tree's own fields), kept as nodes come, change and go.
#[derive(Default)]
pub(crate) struct NodeIndex {
    pins: HashSet<String>,
    links: HashSet<String>,
    decorations: HashSet<String>,
    virtual_lists: HashSet<String>,
    report_sizes: HashSet<String>,
    highlights: HashSet<String>,
    portals: HashSet<String>,
    modals: HashSet<String>,
    dismissers: HashSet<String>,
    surfaces: HashSet<String>,
    scenes: HashSet<String>,
    pointer_reporters: HashSet<String>,
    /// Nodes taking `pointerDown`/`pointerUp`/`pointerCancel`, `doubleClick` and `wheel`.
    press_reporters: HashSet<String>,
    double_clickers: HashSet<String>,
    wheel_reporters: HashSet<String>,
    group_hover_styled: HashSet<String>,
    group_active_styled: HashSet<String>,
    titlebars: HashSet<String>,
    dims: HashSet<String>,
    inert: HashSet<String>,
    focus_reporters: HashSet<String>,
    /// Nodes taking drags from other apps (`dataDropTarget`).
    data_drop_targets: HashSet<String>,
    inactive_styled: HashSet<String>,
    sticky: HashSet<String>,
    ordered: HashSet<String>,
    maximize_buttons: HashSet<String>,
    current_colored: HashSet<String>,
    /// Nodes with a non-zero `zIndex`, and it.
    z_index: HashMap<String, f32>,
}

impl Tree {
    /// Moves `id` between the index's sets as its flags go from `old` to `new`.
    fn reindex(&mut self, id: &str, old: NodeFlags, new: NodeFlags) {
        if old == new {
            return;
        }
        let changed = old.bits ^ new.bits;
        if changed & (NodeFlags::DIMS | NodeFlags::INERT) != 0 {
            self.blocked_dirty = true;
        }
        let index = &mut self.index;
        let reading = !index.virtual_lists.is_empty() || !index.report_sizes.is_empty();
        for (bit, set) in [
            (NodeFlags::SPIN, &mut self.spinning),
            (NodeFlags::TRANSFORM, &mut self.transformed),
            (NodeFlags::RUN, &mut self.run_texts),
            (NodeFlags::LINK, &mut index.links),
            (NodeFlags::DECORATION, &mut index.decorations),
            (NodeFlags::PIN, &mut index.pins),
            (NodeFlags::VIRTUAL_LIST, &mut index.virtual_lists),
            (NodeFlags::REPORT_SIZE, &mut index.report_sizes),
            (NodeFlags::HIGHLIGHT, &mut index.highlights),
            (NodeFlags::PORTAL, &mut index.portals),
            (NodeFlags::MODAL, &mut index.modals),
            (NodeFlags::DISMISS, &mut index.dismissers),
            (NodeFlags::SURFACE, &mut index.surfaces),
            (NodeFlags::SCENE, &mut index.scenes),
            (NodeFlags::REPORT_POINTER, &mut index.pointer_reporters),
            (NodeFlags::GROUP_HOVER, &mut index.group_hover_styled),
            (NodeFlags::GROUP_ACTIVE, &mut index.group_active_styled),
            (NodeFlags::REPORT_PRESS, &mut index.press_reporters),
            (NodeFlags::DOUBLE_CLICK, &mut index.double_clickers),
            (NodeFlags::REPORT_WHEEL, &mut index.wheel_reporters),
            (NodeFlags::DIMS, &mut index.dims),
            (NodeFlags::INERT, &mut index.inert),
            (NodeFlags::FOCUS_WITHIN, &mut index.focus_reporters),
            (NodeFlags::DATA_DROP, &mut index.data_drop_targets),
            (NodeFlags::INACTIVE, &mut index.inactive_styled),
            (NodeFlags::STICKY, &mut index.sticky),
            (NodeFlags::ORDERED, &mut index.ordered),
            (NodeFlags::MAXIMIZE, &mut index.maximize_buttons),
            (NodeFlags::CURRENT_COLOR, &mut index.current_colored),
        ] {
            if changed & bit == 0 {
                continue;
            }
            if new.bits & bit != 0 {
                set.insert(id.to_string());
            } else {
                set.remove(id);
            }
        }
        if old.z_index != new.z_index {
            if new.z_index == 0 {
                index.z_index.remove(id);
            } else {
                index
                    .z_index
                    .insert(id.to_string(), f32::from_bits(new.z_index));
            }
        }
        if !reading && (!index.virtual_lists.is_empty() || !index.report_sizes.is_empty()) {
            self.positions_stale = true;
        }
        // Stacking reads none of these.
        let unstacked = NodeFlags::SURFACE
            | NodeFlags::SCENE
            | NodeFlags::REPORT_POINTER
            | NodeFlags::GROUP_HOVER
            | NodeFlags::GROUP_ACTIVE
            | NodeFlags::REPORT_PRESS
            | NodeFlags::DOUBLE_CLICK
            | NodeFlags::REPORT_WHEEL
            | NodeFlags::DIMS
            | NodeFlags::INERT
            | NodeFlags::FOCUS_WITHIN
            | NodeFlags::DATA_DROP
            | NodeFlags::LAYOUT
            | NodeFlags::INACTIVE
            | NodeFlags::VISIBILITY
            | NodeFlags::MAXIMIZE
            | NodeFlags::CURRENT_COLOR;
        if old.z_index != new.z_index || changed & !unstacked != 0 {
            self.stacking_stale = true;
        }
    }

    /// The index built again from every entry (a whole update replaces the tree).
    fn rebuild_index(&mut self) {
        self.index = NodeIndex::default();
        self.spinning.clear();
        self.transformed.clear();
        self.run_texts.clear();
        let mut flags = Vec::new();
        for (id, entry) in self.entries.iter() {
            if entry.node.kind == "titlebar" {
                self.index.titlebars.insert(id.clone());
            }
            let node_flags = NodeFlags::of(&entry.node);
            if node_flags != NodeFlags::default() {
                flags.push((id.clone(), node_flags));
            }
        }
        for (id, flags) in flags {
            self.reindex(&id, NodeFlags::default(), flags);
        }
        self.stacking_stale = true;
    }

    /// `a` before `b` in document order (a preorder walk), from their ancestor chains.
    pub(super) fn document_order(&self, a: &str, b: &str) -> std::cmp::Ordering {
        let chain = |id: &str| {
            let mut chain: Vec<NodeKey> = self.entries.key(id).into_iter().collect();
            let mut current = self.entries.get(id).and_then(|entry| entry.parent);
            while let Some(parent) = current {
                current = self.entries.get(parent).and_then(|entry| entry.parent);
                chain.push(parent);
            }
            chain.reverse();
            chain
        };
        let (a, b) = (chain(a), chain(b));
        let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        match (a.get(shared), b.get(shared)) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Less,
            (Some(_), None) => std::cmp::Ordering::Greater,
            (Some(x), Some(y)) => {
                let siblings = shared
                    .checked_sub(1)
                    .and_then(|at| self.entries.get(a[at]))
                    .map_or(&[][..], |parent| parent.children.as_slice());
                let position = |id: &NodeKey| siblings.iter().position(|child| child == id);
                position(x).cmp(&position(y))
            }
        }
    }

    /// Every node in document order, built on first use after the structure changed.
    pub(crate) fn order(&self) -> &[NodeKey] {
        self.order.get_or_init(|| {
            let mut order = Vec::with_capacity(self.entries.len());
            let mut stack: Vec<NodeKey> = self.entries.key(&self.root).into_iter().collect();
            while let Some(key) = stack.pop() {
                let Some(entry) = self.entries.get(key) else {
                    continue;
                };
                order.push(key);
                stack.extend(entry.children.iter().rev());
            }
            order
        })
    }

    /// The stacking levels, stacked parents, pinned boxes and portal order, from the index:
    /// only the nodes with a `zIndex`, a portal or a pin, and their ancestors, are visited.
    fn refresh_stacking(&mut self) {
        self.stacking_stale = false;
        // Every other node's highest `zIndex` in its subtree is 0.
        let mut raised: Vec<(usize, NodeKey)> = Vec::new();
        let mut seen: HashSet<NodeKey> = HashSet::default();
        for id in self.index.z_index.keys() {
            let mut current = self.entries.key(id);
            while let Some(key) = current {
                if !self.entries.contains_key(key) || !seen.insert(key) {
                    break;
                }
                current = self.entries[key].parent;
            }
        }
        for key in seen {
            let mut depth = 0;
            let mut current = self.entries[key].parent;
            while let Some(parent) = current {
                depth += 1;
                current = self.entries[parent].parent;
            }
            raised.push((depth, key));
        }
        raised.sort_by_key(|&(depth, _)| std::cmp::Reverse(depth));
        let mut stacking: HashMap<NodeKey, f32> = HashMap::default();
        for &(_, key) in &raised {
            let entry = &self.entries[key];
            let own = self
                .index
                .z_index
                .get(&entry.node.id)
                .copied()
                .unwrap_or(0.0);
            let highest = entry.children.iter().fold(own, |highest, child| {
                highest.max(stacking.get(child).copied().unwrap_or(0.0))
            });
            stacking.insert(key, highest);
        }
        let mut stacked_parents = HashSet::default();
        for &(_, key) in &raised {
            let Some(parent) = self.entries[key].parent else {
                continue;
            };
            if stacked_parents.contains(&parent) {
                continue;
            }
            let mut levels = self.entries[parent]
                .children
                .iter()
                .map(|child| stacking.get(child).copied().unwrap_or(0.0));
            if levels
                .next()
                .is_some_and(|first| levels.any(|level| level != first))
            {
                stacked_parents.insert(parent);
            }
        }
        // CSS paints a positioned box with no `zIndex` (a sticky one, an absolute one beside
        // it) over the in-flow boxes beside it, in tree order: over them in their parent, where
        // the parent's own level stays theirs.
        let mut sticky_layers: HashMap<NodeKey, Vec<NodeKey>> = HashMap::default();
        let mut layered = HashSet::default();
        for id in &self.index.sticky {
            let Some(parent) = self.entries.get(id.as_str()).and_then(|entry| entry.parent) else {
                continue;
            };
            if sticky_layers.contains_key(&parent) {
                continue;
            }
            let layer: Vec<NodeKey> = self.entries[parent]
                .children
                .iter()
                .copied()
                .filter(|&child| {
                    let entry = &self.entries[child];
                    !entry.node.portal
                        && !self.index.z_index.contains_key(&entry.node.id)
                        && (entry.flags.bits & NodeFlags::STICKY != 0
                            || entry.node.string(StyleKey::Position, "relative") == "absolute")
                })
                .collect();
            for &child in &layer {
                let level = stacking.entry(child).or_insert(0.0);
                *level = level.max(f32::MIN_POSITIVE);
                layered.insert(child);
            }
            sticky_layers.insert(parent, layer);
        }
        let ordered_parents = self
            .index
            .ordered
            .iter()
            .filter_map(|id| self.entries.get(id.as_str())?.parent)
            .collect();
        self.stacked_parents = stacked_parents;
        self.ordered_parents = ordered_parents;
        self.sticky_layers = sticky_layers;
        self.layered = layered;
        self.stacking = stacking;
        let mut pinned = HashSet::default();
        for id in &self.index.pins {
            let mut current = self.entries.key(id);
            while let Some(key) = current {
                let entry = &self.entries[key];
                if !pinned.insert(entry.node.id.clone()) {
                    break;
                }
                current = entry.parent;
            }
        }
        self.layout_pinned = pinned;
        let mut portals = self.portal_roots();
        // A portal inside another stacks at least as high (ties keep document order: inner above).
        let level = |id: &String| {
            let key = self.entries[id].node.key;
            let mut level = self.stacking.get(&key).copied().unwrap_or(0.0);
            let mut parent = self.entries[key].parent;
            while let Some(parent_key) = parent {
                if self.entries[parent_key].node.portal {
                    level = level.max(self.stacking.get(&parent_key).copied().unwrap_or(0.0));
                }
                parent = self.entries[parent_key].parent;
            }
            level
        };
        let mut levels: Vec<(f32, String)> = portals.drain(..).map(|id| (level(&id), id)).collect();
        levels.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.portal_order = levels.into_iter().map(|(_, id)| id).collect();
    }
    /// Whether the hit-testing caches match a fresh rebuild and every node
    /// with a motion is tracked as animating.
    #[cfg(test)]
    pub(crate) fn hit_caches_are_fresh(&mut self) -> bool {
        let animating_ok = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.animates())
            .all(|(id, _)| self.animating.contains(id));
        let snapshot = |tree: &Self| {
            let index = &tree.index;
            (
                tree.stacked_parents.clone(),
                tree.ordered_parents.clone(),
                tree.sticky_layers.clone(),
                tree.portal_order.clone(),
                tree.transformed.clone(),
                tree.run_texts.clone(),
                tree.spinning.clone(),
                tree.layout_pinned.clone(),
                [
                    index.links.clone(),
                    index.decorations.clone(),
                    index.virtual_lists.clone(),
                    index.report_sizes.clone(),
                    index.highlights.clone(),
                    index.portals.clone(),
                    index.modals.clone(),
                    index.dismissers.clone(),
                    index.surfaces.clone(),
                    index.scenes.clone(),
                    index.pointer_reporters.clone(),
                    index.group_hover_styled.clone(),
                    index.group_active_styled.clone(),
                    index.titlebars.clone(),
                    index.press_reporters.clone(),
                    index.double_clickers.clone(),
                    index.wheel_reporters.clone(),
                    index.inactive_styled.clone(),
                    index.maximize_buttons.clone(),
                ],
                index
                    .z_index
                    .iter()
                    .map(|(id, z)| (id.clone(), z.to_bits()))
                    .collect::<HashMap<_, _>>(),
                tree.order().to_vec(),
            )
        };
        let cached = snapshot(self);
        self.rebuild_index();
        self.order = std::cell::OnceCell::new();
        self.refresh_stacking();
        animating_ok && cached == snapshot(self)
    }
    /// Children of `id` in paint order (`ordered_children`), borrowed when no reordering is
    /// needed.
    fn hit_order<'a>(&self, id: &str, children: &'a [NodeKey]) -> std::borrow::Cow<'a, [NodeKey]> {
        match self.entries.key(id) {
            Some(key) => self.ordered_children(key, children, None),
            None => std::borrow::Cow::Borrowed(children),
        }
    }

    /// The children of `key` in paint order (hit testing walks it backwards): by stacking
    /// level, ties in CSS `order` and then in document order, the positioned ones beside a
    /// sticky box (`sticky_layers`) over the rest; borrowed when that is document order. With
    /// `reach` (from, to), only the ones whose bounds may reach it (`children_in_y`) and the
    /// positioned ones that may show there.
    fn ordered_children<'a>(
        &self,
        key: NodeKey,
        children: &'a [NodeKey],
        reach: Option<(f64, f64)>,
    ) -> std::borrow::Cow<'a, [NodeKey]> {
        // A block box lays out and paints its children in document order.
        let ordered = !self.ordered_parents.is_empty()
            && self.ordered_parents.contains(&key)
            && self.entries[key].node.string(StyleKey::Display, "flex") != "block";
        if ordered || (!self.stacked_parents.is_empty() && self.stacked_parents.contains(&key)) {
            let level = |child: &NodeKey| self.stacking.get(child).copied().unwrap_or(0.0);
            let order = |child: &NodeKey| {
                if ordered {
                    css_layout::css_order(&self.entries[*child].node)
                } else {
                    0
                }
            };
            let mut sorted = children.to_vec();
            sorted.sort_by(|a, b| {
                level(a)
                    .total_cmp(&level(b))
                    .then_with(|| order(a).cmp(&order(b)))
            });
            return std::borrow::Cow::Owned(sorted);
        }
        let reached = match reach {
            Some((from, to)) => self.children_in_y(key, children, from, to),
            None => children,
        };
        let Some(layer) = (!self.sticky_layers.is_empty())
            .then(|| self.sticky_layers.get(&key))
            .flatten()
        else {
            return std::borrow::Cow::Borrowed(reached);
        };
        // A sticky box moves down from where it lies by its `top`, up by its `bottom`.
        let shows = |child: &&NodeKey| {
            let entry = &self.entries[**child];
            let Some((from, to)) = reach.filter(|_| entry.flags.bits & NodeFlags::STICKY != 0)
            else {
                return true;
            };
            let style = &entry.node.style;
            (entry.bounds.y1 >= from || !style.at(StyleKey::Top).is_null())
                && (entry.bounds.y0 <= to || !style.at(StyleKey::Bottom).is_null())
        };
        std::borrow::Cow::Owned(
            reached
                .iter()
                .filter(|child| !self.layered.contains(*child))
                .chain(layer.iter().filter(shows))
                .copied()
                .collect(),
        )
    }

    /// The portal layers (`is_portal_root`) in document order.
    fn portal_roots(&self) -> Vec<String> {
        let mut roots: Vec<String> = self
            .index
            .portals
            .iter()
            .filter(|id| self.entries.contains_key(*id) && self.is_portal_root(id))
            .cloned()
            .collect();
        roots.sort_by(|a, b| self.document_order(a, b));
        roots
    }

    /// A portal painted and hit-tested as its own layer: every portal but one whose parent
    /// is a portal (that parent draws it in place). One nested deeper (a Select's list in a
    /// Modal) is a layer too, after its ancestor's in document order, so it shows above it.
    pub(super) fn is_portal_root(&self, id: &str) -> bool {
        let entry = &self.entries[id];
        entry.node.portal
            && entry
                .parent
                .is_none_or(|parent| !self.entries[parent].node.portal)
    }

    pub fn new(root: Node) -> Self {
        // Sized for the document: a layout node is over a kilobyte, and growing by doubling
        // would leave up to half the slots unused.
        let nodes = node_count(&root);
        let mut tree = Self {
            root: root.id.clone(),
            entries: Entries::default(),
            order: std::cell::OnceCell::new(),
            index: NodeIndex::default(),
            stacking_stale: false,
            layout: TaffyTree::with_capacity(nodes),
            text: TextEngine::new(),
            highlight_ranges: HashMap::default(),
            highlight_counts: HashMap::default(),
            highlight_count_queries: HashMap::default(),
            highlight_focus: HashMap::default(),
            highlight_match_cache: HashMap::default(),
            #[cfg(test)]
            highlight_searches: 0,
            highlight_dirty: true,
            defer_offscreen: false,
            deferred_boundaries: Vec::new(),
            deferred_texts: HashSet::default(),
            layout_styles: HashMap::default(),
            shapes_at_eviction: 0,
            width_independent_memo: std::cell::RefCell::new(None),
            images: image_cache::ImageCache::default(),
            image_loader: image_decode::local_loader(),
            image_sources: HashMap::default(),
            rich_worker: Default::default(),
            rich_pending: HashMap::default(),
            rich_generation: 0,
            rich_scrolls: Vec::new(),
            rich_rescrolls: 0,
            rich_landed: false,
            image_ids: HashSet::default(),
            image_visible: HashSet::default(),
            images_painted_missing: HashSet::default(),
            image_drawn: HashMap::default(),
            animated_images: HashMap::default(),
            image_animations: HashMap::default(),
            image_loads: HashMap::default(),
            image_animations_unseen: false,
            image_animations_seen_again: false,
            video_frames: HashMap::default(),
            video_display: HashMap::default(),
            video_painted: HashSet::default(),
            surface_frames: HashMap::default(),
            surface_painted: HashSet::default(),
            scene_frames: HashMap::default(),
            released_images: HashSet::default(),
            failed_images: HashSet::default(),
            scroll_animations: HashMap::default(),
            scroll_requests: Vec::new(),
            pending_roving: None,
            type_ahead: None,
            wheel_latch: None,
            wheel_latch_at: None,
            wheel_moved: [false; 2],
            fling_taken: Vec::new(),
            overscroll: overscroll::State::default(),
            remote_images: HashMap::default(),
            remote_requests: Vec::new(),
            remote_wanted: None,
            remote_last: Vec::new(),
            remote_painted: Vec::new(),
            remote_image_named: |_| {},
            #[cfg(target_os = "windows")]
            icon_frames: IconFrames::default(),
            image_last_used: HashMap::default(),
            image_generation: 0,
            svgs: HashMap::default(),
            svg_images: HashMap::default(),
            dark_scheme: false,
            svg_frame: 0,
            canvases: Default::default(),
            virtual_measurements: HashMap::default(),
            pending_layout_events: Vec::new(),
            hover_after_scroll: false,
            hover_scrolled: false,
            pointer_hovers: true,
            reported_sizes: HashMap::default(),
            last_pointer_report: Vec::new(),
            pointer_capture: None,
            pending_interaction_events: Vec::new(),
            pending_motion_events: Vec::new(),
            motion_waits: HashSet::default(),
            filtering: None,
            filter_images: HashMap::default(),
            motion_time_ms: 0.0,
            motion_frame_ms: MOTION_FRAME_MS,
            caret_activity_ms: 0.0,
            edit_history: HashMap::default(),
            edits: HashMap::default(),
            edit_menu: None,
            popup_menu: None,
            popup_choices: Vec::new(),
            popup_swallow: None,
            touch_select: None,
            clipboard_has_text: || false,
            frame_overlay: None,
            virtual_focus: None,
            stacking: HashMap::default(),
            stacked_parents: HashSet::default(),
            ordered_parents: HashSet::default(),
            sticky_layers: HashMap::default(),
            layered: HashSet::default(),
            portal_order: Vec::new(),
            transformed: HashSet::default(),
            spinning: HashSet::default(),
            composed_spins: HashSet::default(),
            composed_spins_now: HashSet::default(),
            spins_shown: HashSet::default(),
            spins_shown_now: HashSet::default(),
            spin_images: HashMap::default(),
            spin_compositing: None,
            display_frame_ms: MOTION_FRAME_MS,
            run_texts: HashSet::default(),
            layout_pinned: HashSet::default(),
            dirty_entries: HashSet::default(),
            retired_entries: Vec::new(),
            releasing: Vec::new(),
            made: 0,
            sliced: false,
            retired_max: RETIRED_MAX,
            text_forget: HashMap::default(),
            deferred_subtrees: Vec::new(),
            deferred_subtrees_at: None,
            deferring_since: None,
            created_subtrees: None,
            positions_stale: false,
            window_chrome_suppressed: false,
            window_fullscreen: false,
            viewport: (0.0, 0.0, 0.0, 0.0),
            overlay_area: None,
            dirty: Dirty::all(),
            hovered: None,
            hover_styled: Vec::new(),
            group_hovered: Vec::new(),
            window_focused: true,
            visual_snapshot_ids: Vec::new(),
            state_candidates: Vec::new(),
            dimmed: HashSet::default(),
            inert_keys: HashSet::default(),
            blocked_dirty: false,
            focus_within: (None, Vec::new()),
            vertical_goal: None,
            animating: HashSet::default(),
            layout_moves: Vec::new(),
            reparented_shown: HashMap::default(),
            layout_motion_size: None,
            layout_update_ms: None,
            layout_hosts: HashSet::default(),
            layout_hosts_stale: false,
            focused: None,
            focus_stop: None,
            last_focused: None,
            left_field: None,
            focus_gone: false,
            key_end: None,
            focus_visible: false,
            pressed: None,
            long_press: Default::default(),
            press: Default::default(),
            pinch_target: None,
            pressed_link: None,
            pressed_diff_row: None,
            scroll_drag: None,
            pointer_drag: None,
            system_drag: None,
            auto_scroll_at: None,
            splitter_grab: None,
            active_linger: None,
            press_groups: PressGroups::default(),
            synced_group_active: (0, [true; 2], Vec::new()),
            drag_threshold: DRAG_THRESHOLD,
            mouse: (-1.0, -1.0),
            pointer_left_at: (-1.0, -1.0),
            caret: 0,
            selection_anchor: None,
            text_dragging: false,
            static_selection: None,
            static_text_dragging: false,
            reported_selection: None,
            primary_mark: None,
            ime: None,
            client_composition: None,
            client_keys_down: Vec::new(),
            ime_blocked: None,
            ime_ended: Vec::new(),
            ime_finished: None,
            ime_reset_commits: false,
            ime_discard: false,
            ime_finishing: false,
            modal_focus_returns: Vec::new(),
            layouts: 0,
            laid_out_size: None,
            paint_changed: HashSet::default(),
            paint_changed_most: false,
            paint_holds_changed: HashSet::default(),
            paint_changed_depth: 0,
            paint_moved: Vec::new(),
            paint_moved_parents: Vec::new(),
            paint_moves: false,
            paint_retained_scroll: 0,
            paint_hidden: false,
            sticky_painted: HashMap::default(),
            paint_reuse: false,
            child_ranges: Default::default(),
            #[cfg(test)]
            child_ranges_off: false,
            #[cfg(test)]
            child_ranges_used: Default::default(),
            #[cfg(test)]
            placement_batches_off: false,
            #[cfg(test)]
            whole_layouts: 0,
            scene_cache: Default::default(),
            simple_paint_enabled: std::env::var_os("TARVE_SIMPLE_PAINT")
                .is_none_or(|value| value != "0"),
            paint_has_links: true,
            paint_has_decorations: true,
            paints: 0,
            layout_nodes_created: 0,
            measure_calls: 0,
            painted_nodes: 0,
            warnings: Vec::new(),
        };
        tree.layout.set_reuse_rounding(true);
        tree.update(root);
        tree
    }
    pub fn set_window_chrome_suppressed(&mut self, suppressed: bool) -> bool {
        if self.window_chrome_suppressed == suppressed {
            return false;
        }
        self.window_chrome_suppressed = suppressed;
        if let Some(root) = self.entries.get_mut(&self.root) {
            root.layout_dirty = true;
            root.inset_only = false;
            self.dirty_entries.insert(self.root_key());
        }
        self.dirty.layout = true;
        self.dirty.full = true;
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        true
    }
    pub fn set_window_fullscreen(&mut self, fullscreen: bool) -> bool {
        if self.window_fullscreen == fullscreen {
            return false;
        }
        self.window_fullscreen = fullscreen;
        for (id, entry) in &mut self.entries {
            if entry.node.kind == "titlebar" {
                entry.layout_dirty = true;
                entry.inset_only = false;
                self.dirty_entries.insert(id);
            }
        }
        self.dirty.layout = true;
        self.dirty.full = true;
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        true
    }
    /// Moves the native clock without stepping motion tracks. Cheap enough to
    /// run on every input event; tracks catch up on their next frame deadline.
    pub fn advance_clock(&mut self, now_ms: f64) {
        if !now_ms.is_finite() {
            return;
        }
        let caret_was_visible = self.caret_visible();
        if self.spins_need_frames() {
            let frame = self.display_frame_ms;
            let index = |ms: f64| (ms / frame + 1e-6).floor();
            if index(now_ms) > index(self.motion_time_ms) {
                // Only the spinners paint again: the frame's damage is their boxes.
                let turning: Vec<String> = self
                    .spins_shown
                    .iter()
                    .filter(|id| self.spinning.contains(*id) && !self.composed_spins.contains(*id))
                    .cloned()
                    .collect();
                for id in turning {
                    self.mark_paint_changed(&id);
                }
                self.dirty.paint = true;
            }
        }
        self.motion_time_ms = self.motion_time_ms.max(now_ms);
        if self.caret_blink_target().is_some() && caret_was_visible != self.caret_visible() {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        self.advance_image_animations();
        #[cfg(target_os = "windows")]
        self.settle_icon_frames();
    }
    pub fn advance_motion(&mut self, now_ms: f64) {
        if !now_ms.is_finite() {
            return;
        }
        self.advance_clock(now_ms);
        if self.touch_autoscrolling() {
            self.touch_autoscroll();
        }
        self.sync_state_transitions();
        let mut completed = Vec::new();
        let ids: Vec<String> = self.animating.iter().cloned().collect();
        for id in ids {
            let Some(entry) = self.entries.get_mut(&id) else {
                self.animating.remove(&id);
                continue;
            };
            let properties: Vec<String> = entry
                .motions()
                .map(|motions| motions.keys().cloned().collect())
                .unwrap_or_default();
            for property in properties {
                let Some(track) = entry
                    .rare
                    .as_deref_mut()
                    .and_then(|rare| rare.motions.get_mut(&property))
                else {
                    continue;
                };
                let (value, done) = track.value_at(self.motion_time_ms);
                let changed = track
                    .current
                    .iter()
                    .zip(&value)
                    .any(|(current, next)| (current - next).abs() > 0.0001);
                track.current = value;
                if changed || done {
                    if motion_is_layout(&property) {
                        entry.layout_dirty = true;
                        entry.inset_only = false;
                        self.dirty_entries.insert(entry.node.key);
                        self.dirty.layout = true;
                        self.dirty.full = true;
                    }
                    self.dirty.paint = true;
                    self.dirty.full_paint = true;
                }
                if done {
                    completed.push((id.clone(), property));
                }
            }
        }
        let layout_ended = completed.iter().any(|(_, property)| property == "layout");
        for (id, property) in completed {
            if let Some(entry) = self.entries.get_mut(&id) {
                let ended = entry.rare.as_deref_mut().is_none_or(|rare| {
                    rare.motions.remove(&property);
                    rare.motions.is_empty()
                });
                if ended {
                    self.animating.remove(&id);
                }
            }
            self.pending_motion_events
                .push(Event::MotionComplete(MotionComplete { id, property }));
        }
        if layout_ended {
            self.refresh_layout_hosts();
        }
        self.advance_scroll_animations();
        self.advance_overscroll();
        self.advance_auto_scroll();
        let events = self.hover_scrolled_content();
        self.pending_motion_events.extend(events);
    }
    /// After a scroll moved content under the resting pointer: what is under it now hovers,
    /// its hover transitions starting this frame as a pointer move's would.
    fn hover_scrolled_content(&mut self) -> Vec<Event> {
        if !std::mem::take(&mut self.hover_after_scroll)
            || !self.pointer_hovers
            || self.mouse.0 < 0.0
            || self.scroll_drag.is_some()
        {
            return vec![];
        }
        let events = self.hover_at_pointer();
        self.sync_state_transitions();
        // The cursor also follows the run or text under the pointer within the same node.
        self.hover_scrolled = true;
        events
    }
    /// The content zoom changed by `factor` (new over old): the resting pointer stays on the same
    /// screen point, `factor` times nearer the origin in layout px, and the next layout hovers
    /// what is under it there.
    pub fn zoom_pointer(&mut self, factor: f64) {
        if self.mouse.0 < 0.0 {
            return;
        }
        self.mouse = (self.mouse.0 / factor, self.mouse.1 / factor);
        self.hover_after_scroll = true;
    }
    /// A scroll moved content under the resting pointer since the last call: its cursor shape.
    pub fn take_hover_scrolled(&mut self) -> bool {
        std::mem::take(&mut self.hover_scrolled)
    }
    fn advance_scroll_animations(&mut self) {
        if self.scroll_animations.is_empty() {
            return;
        }
        let now = self.motion_time_ms;
        let animations: Vec<(String, ScrollAnimation)> = self
            .scroll_animations
            .iter()
            .map(|(id, animation)| (id.clone(), *animation))
            .collect();
        for (id, mut animation) in animations {
            if !self.entries.contains_key(&id) {
                self.scroll_animations.remove(&id);
                continue;
            }
            if animation.start_ms.is_nan() {
                // Started a frame ago: the first frame after the notch already moves.
                animation.start_ms = now - 1000.0 / 60.0;
                self.scroll_animations.insert(id.clone(), animation);
            }
            if animation.to_end {
                // Rows laid out on the way can outgrow their estimate.
                animation.to = self.entries[&id].scroll_max;
                self.scroll_animations.insert(id.clone(), animation);
            }
            let (offset, _, done) = animation.at(now);
            let mut events = self.scroll_to(&id, offset);
            if !animation.wheel {
                for event in &mut events {
                    event.set_scroll_source("program");
                }
            }
            self.pending_layout_events.extend(events);
            if done {
                self.scroll_animations.remove(&id);
                if animation.to_end {
                    self.key_end_arrived(&id, self.entries[&id].scroll);
                }
            }
        }
    }
    /// Starts transitions for nodes whose hover/active/focus/disabled state
    /// changed since the last sync. Only nodes that held or now hold a state
    /// are visited, so a pointer move never walks the whole tree.
    fn sync_state_transitions(&mut self) {
        let current: Vec<String> = self
            .hovered
            .iter()
            .chain(self.hover_styled.iter())
            // A `groupHover` change transitions as any state change does (CSS `.group:hover .x`).
            .chain(self.group_hovered.iter())
            .chain(self.pressed.iter())
            .chain(self.focused.iter())
            .cloned()
            .collect();
        // So does a `groupActive` one (`.group:active .x`): its members are visited when the
        // groups that show change, not on each frame of a held press.
        let shown = self.shown_group_members();
        let key = (
            self.press_groups.generation,
            shown.map(<[String]>::is_empty),
        );
        let group_active_changed =
            if (self.synced_group_active.0, self.synced_group_active.1) == key {
                Vec::new()
            } else {
                let next = shown.concat();
                let (_, _, mut previous) =
                    std::mem::replace(&mut self.synced_group_active, (key.0, key.1, next.clone()));
                previous.extend(next);
                previous
            };
        let mut current = current;
        if let Some(focused) = self.focused.clone() {
            // Delegating ancestors of the focused field change state with it.
            let mut parent = self.entries.get(&focused).and_then(|entry| entry.parent);
            while let Some(id) = parent {
                if self.delegate_focused(self.entries.id(id)) {
                    current.push(self.entries.id(id).to_string());
                }
                parent = self.entries.get(id).and_then(|entry| entry.parent);
            }
        }
        let mut ids = std::mem::take(&mut self.state_candidates);
        ids.append(&mut self.visual_snapshot_ids);
        ids.extend(current.iter().cloned());
        ids.extend(group_active_changed);
        ids.sort();
        ids.dedup();
        self.visual_snapshot_ids = current;
        let now_ms = self.motion_time_ms;
        for id in ids {
            let Some(entry) = self.entries.get(&id) else {
                continue;
            };
            let new_state = self.visual_state_for(&id, &entry.node);
            let old_state = entry.last_state;
            if old_state == new_state {
                continue;
            }
            let mut started = Vec::new();
            let mut stopped = Vec::new();
            if entry.node.style.contains(StyleKey::Transition) {
                for property in STATE_MOTION_PROPERTIES {
                    // A running `style.animation` owns its properties.
                    if entry
                        .motion(property)
                        .is_some_and(|track| track.repeat.is_some())
                    {
                        continue;
                    }
                    let Some(config) = motion_transition(&entry.node, property) else {
                        continue;
                    };
                    let Some(to) = motion_value(&entry.node, property, new_state) else {
                        continue;
                    };
                    let track = match entry.motion(property) {
                        Some(running) => {
                            MotionTrack::retarget(running, property, to, now_ms, config, true)
                        }
                        None => {
                            let Some(from) = motion_value(&entry.node, property, old_state) else {
                                continue;
                            };
                            MotionTrack::new(property, from, to, now_ms, config, true)
                        }
                    };
                    match track {
                        Some(track) => started.push(((*property).to_string(), track)),
                        None => stopped.push(*property),
                    }
                }
            }
            let entry = self.entries.get_mut(&id).expect("entry checked above");
            entry.last_state = new_state;
            for property in stopped {
                if let Some(rare) = entry.rare.as_deref_mut()
                    && rare
                        .motions
                        .get(property)
                        .is_some_and(|track| track.state_driven)
                {
                    rare.motions.remove(property);
                }
            }
            if !started.is_empty() {
                entry.rare_mut().motions.extend(started);
                self.animating.insert(id.clone());
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn motion_values(&self, id: &str, property: &str) -> Option<Vec<f32>> {
        Some(self.entries.get(id)?.motion(property)?.current.clone())
    }
    pub fn active_motion_count(&self) -> usize {
        self.animating
            .iter()
            .filter_map(|id| self.entries.get(id))
            .map(|entry| entry.motions().map_or(0, HashMap::len))
            .sum::<usize>()
            + self.scroll_animations.len()
            + usize::from(self.overscroll_animating())
            + usize::from(self.auto_scrolling())
    }
    pub fn next_motion_tick_ms(&self) -> Option<f64> {
        self.animating
            .iter()
            .filter_map(|id| self.entries.get(id))
            .flat_map(|entry| entry.motions().into_iter().flat_map(HashMap::values))
            .map(|track| {
                if self.motion_time_ms < track.start_ms {
                    track.start_ms
                } else {
                    self.next_frame_ms().min(track.end_ms())
                }
            })
            .chain(
                (!self.scroll_animations.is_empty()
                    || self.overscroll_animating()
                    || self.auto_scrolling()
                    || self.touch_autoscrolling())
                .then(|| self.next_frame_ms()),
            )
            .min_by(f64::total_cmp)
    }
    /// Answers each `motionWait` whose properties are all at rest: they arrived, or nothing
    /// ran at all (reduced motion).
    fn settle_motion_waits(&mut self) {
        if self.motion_waits.is_empty() {
            return;
        }
        let entries = &self.entries;
        let events = &mut self.pending_motion_events;
        self.motion_waits.retain(|id| {
            let Some(entry) = entries.get(id) else {
                return false;
            };
            let Some(wait) = entry.node.extra().motion_wait.as_deref() else {
                return false;
            };
            let running = wait.properties.iter().any(|property| {
                entry
                    .motion(property)
                    .is_some_and(|track| track.repeat.is_none())
            });
            if !running {
                events.push(Event::MotionSettled(MotionSettled {
                    id: id.clone(),
                    key: wait.key,
                }));
            }
            running
        });
    }
    pub fn take_motion_events(&mut self) -> Vec<Event> {
        self.settle_motion_waits();
        std::mem::take(&mut self.pending_motion_events)
    }
    pub fn motion_time_ms(&self) -> f64 {
        self.motion_time_ms
    }
    pub fn motion_frame_ms(&self) -> f64 {
        self.motion_frame_ms
    }
    pub fn set_motion_frame_ms(&mut self, frame_ms: f64) {
        if frame_ms.is_finite() && frame_ms > 0.0 {
            self.motion_frame_ms = frame_ms;
        }
    }
    /// Next point on a fixed grid of animation frames. A frame that wakes late
    /// does not push the grid back, so the clock keeps its rate (a "+ frame"
    /// schedule ran at ~52 fps for a 60 Hz clock).
    fn next_frame_ms(&self) -> f64 {
        self.next_frame_on(self.motion_frame_ms)
    }
    fn next_frame_on(&self, frame: f64) -> f64 {
        next_frame_after(self.motion_time_ms, frame)
    }
    /// The compositor did not take the spinners the last paint handed it: they paint again.
    #[cfg(target_os = "windows")]
    pub(crate) fn forget_composed_spins(&mut self) {
        for id in std::mem::take(&mut self.composed_spins) {
            self.mark_paint_changed(&id);
        }
        self.dirty.paint = true;
    }
    /// Spinners the system compositor turns (no frames from the app for them).
    pub(crate) fn composed_spin_count(&self) -> usize {
        self.composed_spins.len()
    }
    /// Whether a spinner turns by the app's frames: one the compositor does not turn.
    fn spins_need_frames(&self) -> bool {
        self.spins_shown
            .iter()
            .any(|id| self.spinning.contains(id) && !self.composed_spins.contains(id))
    }
    /// The display's refresh interval (the window's monitor), at which spinners the
    /// compositor cannot turn repaint.
    pub fn set_display_frame_ms(&mut self, frame_ms: f64) {
        if frame_ms.is_finite() && frame_ms > 0.0 {
            self.display_frame_ms = frame_ms;
        }
    }
    /// Earliest native clock deadline: motion frames, spinner frames, the next frame of an
    /// animated image on screen or the next caret blink phase.
    pub fn next_clock_tick_ms(&self) -> Option<f64> {
        let spin = self
            .spins_need_frames()
            .then(|| self.next_frame_on(self.display_frame_ms));
        [
            self.next_motion_tick_ms(),
            self.next_caret_blink_ms(),
            spin,
            self.next_image_frame_ms(),
            #[cfg(target_os = "windows")]
            self.icon_frames.next_settle_ms(),
        ]
        .into_iter()
        .flatten()
        .min_by(f64::total_cmp)
    }
    fn caret_blink_target(&self) -> Option<&str> {
        let id = self.focused.as_deref()?;
        let entry = self.entries.get(id)?;
        (matches!(entry.node.kind.as_str(), "input" | "textarea")
            && !entry.node.disabled
            && self.user_select_mode(id) != UserSelectMode::None)
            .then_some(id)
    }
    /// Caret blinks after activity and settles solid once idle, so an idle
    /// focused editor schedules no further frames.
    pub(crate) fn caret_visible(&self) -> bool {
        let elapsed = self.motion_time_ms - self.caret_activity_ms;
        if !(0.0..CARET_BLINK_IDLE_MS).contains(&elapsed) {
            return true;
        }
        ((elapsed / CARET_BLINK_MS).floor() as u64).is_multiple_of(2)
    }
    pub fn next_caret_blink_ms(&self) -> Option<f64> {
        self.caret_blink_target()?;
        let elapsed = (self.motion_time_ms - self.caret_activity_ms).max(0.0);
        if elapsed >= CARET_BLINK_IDLE_MS {
            return None;
        }
        let next = ((elapsed / CARET_BLINK_MS).floor() + 1.0) * CARET_BLINK_MS;
        Some(self.caret_activity_ms + next.min(CARET_BLINK_IDLE_MS))
    }
    fn touch_caret(&mut self) {
        if !self.caret_visible() {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        self.caret_activity_ms = self.motion_time_ms;
    }
    pub fn update(&mut self, root: Node) {
        self.layout_update_ms.get_or_insert(self.motion_time_ms);
        let previous_modal = self.active_modal().map(str::to_string);
        let previous_focus = self.focused.clone();
        // The first build sizes the entries for the document up front (grown by doubling, the
        // map copied itself at every step). Later ones grow as they go: a full-size map from
        // the start would sit beside the old tree and the new document for the whole update.
        let capacity = update_capacity(self.entries.len(), || node_count(&root));
        let emptied = self.entries.emptied(capacity);
        let mut old = std::mem::replace(&mut self.entries, emptied);
        self.order = std::cell::OnceCell::new();
        self.root = root.id.clone();
        let key = self.key_for(&old, &root.id);
        self.insert(root, key, &mut old, None);
        // As `remove_entries` does: a focused node gone leaves its nearest remaining ancestor.
        if let Some(id) = self
            .focused
            .as_deref()
            .filter(|id| !self.entries.contains_key(*id))
        {
            let mut parent = old.get(id).and_then(|entry| entry.parent);
            while let Some(key) = parent.filter(|key| !self.entries.contains_key(*key)) {
                parent = old.get(key).and_then(|entry| entry.parent);
            }
            if let Some(key) = parent {
                self.last_focused = Some(self.entries.id(key).to_string());
                self.focus_gone = true;
            }
        }
        self.rebuild_index();
        self.blocked_dirty = true;
        self.refresh_blocked_subtrees();
        if !old.is_empty() {
            self.dirty = Dirty::all();
        }
        for removed in old.values() {
            if !self.layout_hosts.is_empty() && self.layout_hosts.contains(&removed.node.key) {
                self.layout_hosts_stale = true;
            }
            if let Some(layout_id) = removed.layout_id {
                self.layout
                    .remove(layout_id)
                    .expect("retained layout node exists");
            }
        }
        for id in old.keys() {
            self.forget_rich(id);
        }
        // What a removed text left there goes with every other gone node's below.
        self.text_forget.clear();
        self.text
            .retain(|key| self.entries.contains_key(key.node()));
        let entries = &self.entries;
        self.deferred_boundaries
            .retain(|&key| entries.contains_key(key));
        self.deferred_texts.retain(|&key| entries.contains_key(key));
        self.prune_images();
        self.prune_svgs();
        let (modal_changed, restore_focus) =
            self.modal_focus_transition(previous_modal, previous_focus);
        let keyboard = self.focus_visible;
        self.prune_interaction(modal_changed);
        if let Some(id) = restore_focus {
            self.focus_with_visibility(&id, keyboard);
        }
        self.refresh_stacking();
        self.recheck_layout_hosts();
    }
    /// The handle `old` held the node with this id under, or a new one.
    fn key_for(&mut self, old: &Entries, id: &str) -> NodeKey {
        old.get(id)
            .map_or_else(|| self.allocate_key(Some(old)), |entry| entry.node.key)
    }
    /// A handle for a new node that nothing still holds: not an entry of `old` (an update's
    /// tree, moving over), nor a removed node's waiting to be freed after the frame.
    fn allocate_key(&mut self, old: Option<&Entries>) -> NodeKey {
        self.made += 1;
        let (retired, forget) = (&self.retired_entries, &self.text_forget);
        let releasing = &self.releasing;
        self.entries.allocate(|key| {
            old.is_some_and(|old| old.contains_key(key))
                || forget.contains_key(&key)
                || retired.iter().any(|entry| entry.node.key == key)
                || releasing.iter().any(|entry| entry.node.key == key)
        })
    }
    fn insert(&mut self, mut node: Node, key: NodeKey, old: &mut Entries, parent: Option<NodeKey>) {
        // Store the hierarchy once. Entries own only their properties and child handles.
        let children = std::mem::take(&mut node.children);
        let child_keys: Vec<NodeKey> = children
            .iter()
            .map(|child| self.key_for(old, &child.id))
            .collect();
        let previous = old.remove(node.id.as_str()).map(|entry| *entry);
        if !self.layout_hosts.is_empty()
            && previous
                .as_ref()
                .is_some_and(|entry| entry.parent != parent)
            && self.layout_hosts.contains(&key)
        {
            self.layout_hosts_stale = true;
        }
        self.reconcile_node(node, key, child_keys.clone(), previous, false);
        self.entries[key].parent = parent;
        for (child, child_key) in children.into_iter().zip(child_keys) {
            self.insert(child, child_key, old, Some(key));
        }
    }
    /// Takes `node` into the tree under handle `key` in place of `previous` (its entry,
    /// removed, under the same handle), with these children. `listed`: the entries list its
    /// id already (`Entries::take`); otherwise no entry has it.
    fn reconcile_node(
        &mut self,
        mut node: Node,
        key: NodeKey,
        child_ids: Vec<NodeKey>,
        mut previous: Option<Entry>,
        listed: bool,
    ) {
        node.key = key;
        // What came before is compared as it came, not as its `currentcolor` resolved.
        if let Some(prev) = &mut previous
            && let Some(authored) = prev
                .rare
                .as_deref_mut()
                .and_then(|rare| rare.authored_style.take())
        {
            prev.node.style = authored;
        }
        // The text engine finds a node's state by the kind it was kept for (`TextEngine::forget`):
        // a removal later looks only by the new kind.
        if let Some(prev) = &previous
            && prev.node.kind != node.kind
        {
            self.text.forget(key, prev.node.kind);
        }
        // A node that starts asking for its size (a ResizeObserver, a layout read)
        // is answered on the next layout, even if nothing else moved.
        if node.report_size
            && previous
                .as_ref()
                .is_some_and(|entry| !entry.node.report_size)
        {
            self.reported_sizes.remove(&node.id);
            self.dirty.layout = true;
        }
        // A value the app sent before it saw the user's latest edit: what was typed since stays,
        // and that edit's `change` takes it to the app (`NodeExtra::seen_edits`).
        let seen = node.extra().seen_edits;
        if let Some(seen) = seen {
            let stale = previous.as_ref().filter(|prev| {
                prev.node.kind == node.kind
                    && self
                        .edits
                        .get(&node.id)
                        .is_some_and(|&latest| latest > seen)
            });
            let extra = node.extra_mut();
            extra.seen_edits = None;
            if let Some(prev) = stale {
                extra.value.clone_from(&prev.node.extra().value);
                extra.runs.clone_from(&prev.node.extra().runs);
            }
        }
        // Any external value change invalidates undo history immediately, so a
        // controlled value that later returns to an old string (A -> B -> A)
        // cannot resurrect stale steps. User edits already updated the retained
        // value in set_input, so their echo compares equal and keeps history.
        if let Some(entry) = previous.as_ref() {
            let invalidated = entry.node.kind != node.kind
                || (matches!(node.kind.as_str(), "input" | "textarea")
                    && entry.node.extra().value != node.extra().value
                    && !self.revert_rejected_edit(
                        &node.id,
                        entry.node.extra().value.as_deref(),
                        node.extra().value.as_deref(),
                    ));
            if invalidated {
                self.edit_history.remove(&node.id);
            }
        }
        let mut rich_changed = previous.as_ref().is_none_or(|prev| {
            node.kind != prev.node.kind
                || node.extra().source != prev.node.extra().source
                || node.text != prev.node.text && node.kind != "markdown" && node.kind != "diff"
                || node.extra().language != prev.node.extra().language
                || node.extra().path != prev.node.extra().path
                || node.extra().word_diff != prev.node.extra().word_diff
                || node.extra().collapsed_paths != prev.node.extra().collapsed_paths
                || node.extra().max_lines != prev.node.extra().max_lines
                || node.extra().old_text != prev.node.extra().old_text
                || node.extra().new_text != prev.node.extra().new_text
        });
        let mut shows_previous = false;
        if !rich_changed {
            if let Some(prev) = &previous {
                node.rich = prev.node.rich.clone();
                if matches!(node.kind.as_str(), "markdown" | "diff") {
                    node.text = prev.node.text.clone();
                }
            }
        } else if let Some(kept) = self.queue_rich(&mut node, previous.as_ref()) {
            // Still the previous rendering: nothing to measure or shape again.
            shows_previous = kept;
            rich_changed = !kept;
        } else {
            match node.kind.as_str() {
                "markdown" => {
                    let (plain, rich) = rich::markdown(&node.extra().source);
                    node.text = plain;
                    node.rich = Some(Arc::new(rich));
                }
                "code" => {
                    node.rich = Some(Arc::new(rich::code(
                        &node.text,
                        (!node.extra().language.is_empty())
                            .then_some(node.extra().language.as_str()),
                        (!node.extra().path.is_empty()).then_some(node.extra().path.as_str()),
                    )))
                }
                "diff" => match rich::diff(
                    &node.extra().source,
                    node.extra().old_text.as_deref(),
                    node.extra().new_text.as_deref(),
                    node.extra().word_diff,
                    &node.extra().collapsed_paths,
                    node.extra().max_lines,
                ) {
                    Ok((patch, rich)) => {
                        node.text = rich.display_text().unwrap_or(patch);
                        node.rich = Some(Arc::new(rich));
                    }
                    Err(error) => {
                        self.warnings.push(format!("Diff '{}': {error}", node.id));
                        node.text = format!("Invalid diff: {error}");
                        node.rich = Some(Arc::new(RichContent::Diff {
                            rows: vec![DiffRow {
                                text: node.text.clone(),
                                range: 0..node.text.len(),
                                kind: DiffRowKind::Meta,
                                emphasis: Vec::new(),
                                syntax: Vec::new(),
                                old_line: None,
                                new_line: None,
                                file_path: None,
                                hidden_lines: None,
                                file_header: false,
                                gutter_digits: 1,
                            }],
                            files: Vec::new(),
                            max_columns: node.text.chars().count(),
                            max_line_number: 0,
                        }));
                    }
                },
                _ => {}
            }
        }
        if previous.as_ref().is_none_or(|prev| {
            node.kind != prev.node.kind
                || node.text != prev.node.text
                || node.extra().highlight != prev.node.extra().highlight
                || node.style != prev.node.style
                || node.extra().value != prev.node.extra().value
                || node.extra().src != prev.node.extra().src
                || node.extra().image != prev.node.extra().image
                || child_ids != prev.children
        }) {
            self.highlight_dirty = true;
        }
        let mut layout_dirty = true;
        let mut structure_dirty = true;
        let mut measure_dirty = true;
        if let Some(prev) = &previous {
            let syntax_theme_changed = node.extra().syntax_theme != prev.node.extra().syntax_theme;
            let rebased = seen.is_some()
                && node
                    .extra()
                    .value
                    .as_deref()
                    .is_some_and(|incoming| self.rebase_ime(&node.id, incoming));
            if !rebased
                && let Some(incoming) = node.extra().value.as_deref()
                && let Some(ime) = self
                    .ime
                    .as_ref()
                    .filter(|ime| ime.target == node.id && incoming != ime.base_value)
            {
                let boundary_seen = ime.preedit.is_empty();
                self.ime = None;
                self.ime_blocked = Some(ImeBlock {
                    target: node.id.clone(),
                    boundary_seen,
                    ended: false,
                });
                self.text.layouts.remove(&key.ime());
                self.selection_anchor = None;
                self.vertical_goal = None;
                self.caret = floor_boundary(incoming, self.caret.min(incoming.len()));
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
            if matches!(node.kind.as_str(), "input" | "textarea")
                && node.extra().value.is_none()
                && let Some(value) = &prev.node.extra().value
            {
                node.extra_mut().value = Some(value.clone());
            }
            structure_dirty = prev.structure_dirty || child_ids != prev.children;
            let (layout_style_changed, text_style_changed) =
                style_key_changes(&node.style, &prev.node.style);
            let text_changed = shown_text(&node) != shown_text(&prev.node);
            layout_dirty = prev.layout_dirty
                || node.kind != prev.node.kind
                || node.extra().virtual_list != prev.node.extra().virtual_list
                || layout_style_changed;
            measure_dirty = prev.measure_dirty
                || rich_changed
                || node.extra().src != prev.node.extra().src
                || node.extra().image != prev.node.extra().image
                || node.kind != prev.node.kind
                || text_changed
                || syntax_theme_changed
                || text_style_changed;
            if structure_dirty || layout_dirty || measure_dirty {
                self.dirty.layout = true;
            }
            if rich_changed || text_changed || syntax_theme_changed || text_style_changed {
                self.text.layouts.remove(&key);
                self.text.diff_layouts.remove(&key);
                self.dirty.text = true;
                self.dirty.layout = true;
            }
            let looks_changed = if shows_previous {
                !rich_async::same_but_source(&mut node, &prev.node)
            } else {
                node != *prev.node
            };
            if looks_changed || structure_dirty {
                self.dirty.paint = true;
                self.mark_paint_changed(key);
            }
            if looks_changed
                && !self.positions_stale
                && (!self.index.virtual_lists.is_empty() || !self.index.report_sizes.is_empty())
                && places_otherwise(&prev.node, &node, prev.rect)
            {
                self.positions_stale = true;
            }
        } else {
            self.dirty = Dirty::all();
        }
        if node.kind == "image"
            && let Some(key) = image_cache_key(&node).map(str::to_string)
        {
            self.image_ids.insert(node.id.clone());
            // A key names one image: a new node showing a cached key (a list row
            // scrolled back into view, the same cover twice) reuses the decode.
            let source_changed = previous.as_ref().is_some_and(|entry| {
                entry.node.kind != "image"
                    || entry.node.extra().src != node.extra().src
                    || entry.node.extra().image != node.extra().image
            });
            // A node shown another source (or new) reports its next load, the same image's too.
            if previous.is_none() || source_changed {
                self.image_loads.remove(&node.id);
            }
            // Remote sources load off the UI thread once painted (see paint_node_content).
            let known_failure =
                previous.is_some() && !source_changed && self.failed_images.contains(&key);
            if (source_changed || !self.images.contains_key(&key))
                && !is_remote_image(&node)
                && !known_failure
            {
                // Raster pixels decode later, at the size drawn (`plan_images`); the header
                // gives layout the image's size now.
                match prepare_image(&node) {
                    Ok(prepared) => {
                        self.failed_images.remove(&key);
                        self.store_prepared(&node.id, key, prepared);
                    }
                    Err(e) => {
                        self.images.remove(&key);
                        self.failed_images.insert(key.clone());
                        // The node hears it (`onError`); the host reports it to the app only
                        // when no handler takes it.
                        if previous.is_none() || source_changed {
                            self.pending_layout_events
                                .push(Event::ImageError(ImageError {
                                    id: node.id.clone(),
                                    message: e,
                                    src: node.extra().src.as_str().to_owned(),
                                }));
                        } else {
                            self.warnings.push(format!("Image '{}': {e}", node.id));
                        }
                    }
                }
            } else if is_remote_image(&node) && (previous.is_none() || source_changed) {
                if self.remote_images.get(node.extra().src.as_str())
                    == Some(&RemoteImageState::Failed)
                {
                    // Failed before (another node, an earlier mount): it is not fetched again.
                    self.pending_layout_events
                        .push(Event::ImageError(ImageError {
                            id: node.id.clone(),
                            message: "image failed to load".into(),
                            src: node.extra().src.as_str().to_owned(),
                        }));
                } else if !self.images.contains_key(&key) {
                    // Fetched once painted.
                    (self.remote_image_named)(&node.extra().src);
                }
            }
        }
        if node.kind == "svg" {
            let changed = previous.as_ref().is_none_or(|entry| {
                entry.node.extra().svg != node.extra().svg || entry.node.kind != node.kind
            });
            if changed || !self.svgs.contains_key(&node.id) {
                match crate::svg::compile(&node.extra().svg) {
                    Ok(scene) => {
                        self.svgs.insert(node.id.clone(), scene);
                    }
                    Err(error) => {
                        self.svgs.remove(&node.id);
                        self.warnings.push(format!("SVG '{}': {error}", node.id));
                    }
                }
            }
        } else if !self.svgs.is_empty() {
            self.svgs.remove(&node.id);
        }
        if node.kind == NodeKind::Canvas {
            if previous.as_ref().is_none_or(|entry| {
                entry.node.extra().canvas != node.extra().canvas || entry.node.kind != node.kind
            }) {
                self.sync_canvas_node(&node);
            }
        } else if !self.canvases.is_empty() {
            self.canvases.remove(&node.id);
        }
        let virtual_anchor = if node.extra().virtual_list.is_some() {
            previous
                .as_ref()
                .and_then(|entry| entry.virtual_anchor().cloned())
        } else {
            None
        };
        let virtual_following_tail = node.extra().virtual_list.as_ref().is_some_and(|metadata| {
            metadata.follow_tail
                && previous.as_ref().is_none_or(|entry| {
                    !entry
                        .node
                        .extra()
                        .virtual_list
                        .as_ref()
                        .is_some_and(|previous| previous.follow_tail)
                        || entry.virtual_following_tail()
                })
        });
        let virtual_initial_layout = node.extra().virtual_list.is_some()
            && previous.as_ref().is_none_or(|entry| {
                entry.node.extra().virtual_list.is_none() || entry.virtual_initial_layout()
            });
        let virtual_scroll_generation = if node.extra().virtual_list.is_some() {
            previous
                .as_ref()
                .map_or(0, |entry| entry.virtual_scroll_generation())
        } else {
            0
        };
        let scroll = previous.as_ref().map(|e| e.scroll).unwrap_or_else(|| {
            node.extra()
                .control
                .as_ref()
                .filter(|control| control.role == "virtualList" && control.value.is_finite())
                .map_or(0.0, |control| control.value.max(0.0))
        });
        let motions = motion_tracks_for_node(&node, previous.as_ref(), self.motion_time_ms);
        if let Some(wait) = &node.extra().motion_wait
            && previous
                .as_ref()
                .is_none_or(|entry| entry.node.extra().motion_wait.as_ref() != Some(wait))
        {
            self.motion_waits.insert(node.id.clone());
        }
        let last_state = previous.as_ref().map_or_else(
            || VisualState {
                disabled: node.disabled,
                inactive: !self.window_focused,
                ..VisualState::default()
            },
            |entry| entry.last_state,
        );
        if previous
            .as_ref()
            .is_some_and(|entry| entry.node.disabled != node.disabled)
        {
            self.state_candidates.push(node.id.clone());
        }
        if !self.layout_hosts.is_empty()
            && !motions.contains_key("layout")
            && previous
                .as_ref()
                .is_some_and(|entry| entry.motion("layout").is_some())
        {
            self.layout_hosts_stale = true;
        }
        if motions.is_empty() {
            if !self.animating.is_empty() {
                self.animating.remove(&node.id);
            }
        } else {
            self.animating.insert(node.id.clone());
        }
        if layout_dirty
            || structure_dirty
            || measure_dirty
            || previous
                .as_ref()
                .is_none_or(|entry| entry.layout_id.is_none())
        {
            self.dirty_entries.insert(key);
        }
        if previous.is_none() && node.kind == "titlebar" {
            self.index.titlebars.insert(node.id.clone());
        }
        let flags = NodeFlags::of(&node);
        // A filter or a transform paints past the bounds and lays nothing out: no `positions`
        // drops the parent's range (`children_in_y`).
        if let Some(prev) = &previous
            && let Some(parent) = prev.parent
            && ((prev.flags.bits ^ flags.bits) & NodeFlags::TRANSFORM != 0
                || prev.node.style.get(StyleKey::Filter) != node.style.get(StyleKey::Filter)
                || style_sets_anywhere(&prev.node, StyleKey::Filter)
                    != style_sets_anywhere(&node, StyleKey::Filter))
        {
            self.child_ranges.get_mut().remove(&parent);
        }
        // Positioned beside a sticky box, it paints over the boxes in flow (`sticky_layers`).
        if let Some(prev) = &previous
            && prev
                .parent
                .is_some_and(|parent| self.sticky_layers.contains_key(&parent))
            && prev.node.style.get(StyleKey::Position) != node.style.get(StyleKey::Position)
        {
            self.stacking_stale = true;
        }
        self.reindex(
            &node.id,
            previous
                .as_ref()
                .map_or_else(NodeFlags::default, |entry| entry.flags),
            flags,
        );
        let rare = EntryRare {
            input_scroll_x: previous.as_ref().map_or(0.0, Entry::input_scroll_x),
            virtual_anchor,
            virtual_following_tail,
            virtual_initial_layout,
            virtual_scroll_generation,
            motions,
            authored_style: None,
            current: None,
        };
        let entry = Entry {
            node: SharedNode::new(node),
            children: child_ids,
            parent: previous.as_ref().and_then(|e| e.parent),
            layout_id: previous.as_ref().and_then(|e| e.layout_id),
            layout_dirty,
            inset_only: false,
            structure_dirty,
            measure_dirty,
            subtree_dirty: previous.as_ref().is_none_or(|e| e.subtree_dirty),
            layout_deferred: previous.as_ref().is_some_and(|e| e.layout_deferred),
            flags,
            rect: previous.as_ref().map(|e| e.rect).unwrap_or(BoxRect::ZERO),
            bounds: previous.as_ref().map(|e| e.bounds).unwrap_or(BoxRect::ZERO),
            scroll_x: previous.as_ref().map(|e| e.scroll_x).unwrap_or(0.0),
            scroll_max_x: previous.as_ref().map(|e| e.scroll_max_x).unwrap_or(0.0),
            scroll,
            scroll_max: previous.as_ref().map(|e| e.scroll_max).unwrap_or(0.0),
            rare: (!rare.is_default()).then(|| Box::new(rare)),
            last_state,
        };
        if listed {
            self.entries.insert(entry);
        } else {
            self.entries.insert_new(entry);
        }
    }
    pub fn patch(&mut self, nodes: Vec<Node>) -> Result<(), String> {
        crate::protocol::validate_patch(&nodes)?;
        self.patch_prevalidated(nodes)
    }

    /// `patch` of nodes `protocol::validate_patch` passed already: the window's command, which
    /// the bridge validated before sending it.
    pub(crate) fn patch_prevalidated(&mut self, nodes: Vec<Node>) -> Result<(), String> {
        self.layout_update_ms.get_or_insert(self.motion_time_ms);
        let previous_modal = self.active_modal().map(str::to_string);
        let previous_focus = self.focused.clone();
        // Validate the whole patch before applying any part of it.
        for node in &nodes {
            if !self
                .entries
                .get(&node.id)
                .is_some_and(|entry| entry.node.kind == node.kind)
            {
                return Err(format!(
                    "Patch references a missing or changed node: {}",
                    node.id
                ));
            }
        }
        for node in nodes {
            let previous = self.entries.take(&node.id).unwrap();
            let children = previous.children.clone();
            let key = previous.node.key;
            self.reconcile_node(node, key, children, Some(previous), true);
        }
        self.refresh_blocked_subtrees();
        self.prune_images();
        let (modal_changed, restore_focus) =
            self.modal_focus_transition(previous_modal, previous_focus);
        let keyboard = self.focus_visible;
        self.prune_interaction(modal_changed);
        if let Some(id) = restore_focus {
            self.focus_with_visibility(&id, keyboard);
        }
        // A patch keeps children: stacking changes only with what the index holds.
        if self.stacking_stale {
            self.refresh_stacking();
        }
        self.recheck_layout_hosts();
        Ok(())
    }

    /// Signal updates: each node keeps every field but the style keys and text it is given.
    /// Applied as a patch of the updated nodes, so they validate and invalidate the same way.
    #[cfg(all(test, not(feature = "mimalloc")))]
    pub(crate) fn text_memory_report(&mut self) -> Vec<(&'static str, isize)> {
        self.text.memory_report()
    }

    pub fn set_nodes(&mut self, sets: Vec<crate::protocol::NodeSet>) -> Result<(), String> {
        self.layout_update_ms.get_or_insert(self.motion_time_ms);
        // All or nothing: every node must exist before any changes.
        let mut keys: Vec<NodeKey> = Vec::with_capacity(sets.len());
        for set in &sets {
            match self
                .entries
                .key(&set.id)
                .filter(|&key| self.entries.contains_key(key))
            {
                Some(key) => keys.push(key),
                None => {
                    return Err(format!("Node update references a missing node: {}", set.id));
                }
            }
        }
        let mut nodes: Vec<Node> = Vec::new();
        // A node set twice (two signals of one node) takes both sets, the later on top.
        let mut patched: HashMap<NodeKey, usize> = HashMap::default();
        for (mut set, key) in sets.into_iter().zip(keys) {
            if let Some(&at) = patched.get(&key) {
                let node = &mut nodes[at];
                if let Some(style) = set.style {
                    node.style = crate::protocol::merge_set(&node.style, style);
                }
                if let Some(text) = set.text {
                    node.text = text;
                }
                continue;
            }
            if self.set_node_in_place(&mut set, key) {
                continue;
            }
            patched.insert(key, nodes.len());
            let entry = &self.entries[key];
            let mut node = (*entry.node).clone();
            node.children = Vec::new();
            if let Some(authored) = entry
                .rare
                .as_deref()
                .and_then(|rare| rare.authored_style.as_ref())
            {
                node.style = authored.clone();
            }
            if let Some(style) = set.style {
                node.style = crate::protocol::merge_set(&node.style, style);
            }
            if let Some(text) = set.text {
                node.text = text;
            }
            nodes.push(node);
        }
        if nodes.is_empty() {
            return Ok(());
        }
        self.patch(nodes)
    }

    /// The common signal update, applied to the retained entry without reconciling it: a
    /// colour or opacity (paint only), a box's placement or size (lay out again: what `patch`
    /// marks for a layout key, nothing it measures or stacks), and the text of a plain text
    /// node (measure again). False when the update needs the whole patch path (a transition,
    /// another layout key, rich text…).
    /// Takes the style and text it applies.
    fn set_node_in_place(&mut self, set: &mut crate::protocol::NodeSet, key: NodeKey) -> bool {
        use StyleKey::{Bottom, Height, Left, Right, Top, Width};
        const PAINT_ONLY: &[StyleKey] = &[
            StyleKey::Background,
            StyleKey::Foreground,
            StyleKey::BorderColor,
            StyleKey::Opacity,
        ];
        const PLACEMENT: &[StyleKey] = &[Left, Top, Right, Bottom, Width, Height];
        let Some(entry) = self.entries.get_mut(key) else {
            return false;
        };
        let node = &entry.node;
        // A node whose colours read `currentcolor` holds them resolved, its style as it came apart.
        if node.style.contains(StyleKey::Transition)
            || node.style.contains(StyleKey::Animation)
            || entry.animates()
            || entry.flags.bits & NodeFlags::CURRENT_COLOR != 0
        {
            return false;
        }
        if let Some(style) = &set.style
            && style.keys().any(|key| {
                (!PAINT_ONLY.contains(&key) && !PLACEMENT.contains(&key))
                    // A sticky box's insets move where it paints, not where it lays out.
                    || (entry.flags.bits & NodeFlags::STICKY != 0
                        && matches!(key, Left | Top | Right | Bottom))
            })
        {
            return false;
        }
        let text_changed = set.text.as_ref().is_some_and(|text| *text != node.text);
        if text_changed
            && (node.kind != "text"
                || node.rich.is_some()
                || node.extra().runs.is_some()
                || node.extra().highlight.is_some())
        {
            return false;
        }
        let mut changed = false;
        let placed = set.style.as_ref().is_some_and(|style| {
            style
                .iter()
                .any(|(key, value)| PLACEMENT.contains(&key) && node.style.get(key) != Some(value))
        });
        let resized = set.style.as_ref().is_some_and(|style| {
            style.iter().any(|(key, value)| {
                matches!(key, Width | Height) && node.style.get(key) != Some(value)
            })
        });
        let known_simple = (entry.node.1.get(), entry.node.2.get());
        let keeps_simple = set.style.as_ref().is_none_or(|style| {
            style.iter().all(|(key, value)| {
                matches!(key, StyleKey::Background | StyleKey::Foreground) && plain_colour(value)
            })
        });
        // Insets alone move the box: the layout that places it tells the paint how.
        let mut looks = text_changed;
        if let Some(style) = &mut set.style
            && style
                .iter()
                .any(|(key, value)| node.style.get(key) != Some(value))
        {
            looks |= style.iter().any(|(key, value)| {
                !matches!(key, Left | Top | Right | Bottom) && node.style.get(key) != Some(value)
            });
            for (key, value) in std::mem::take(style) {
                entry.node.style.set_typed(key, value);
            }
            changed = true;
        }
        if placed || text_changed {
            self.dirty_entries.insert(entry.node.key);
        }
        if placed {
            entry.inset_only = !resized && (!entry.layout_dirty || entry.inset_only);
            entry.layout_dirty = true;
            self.dirty.layout = true;
            self.highlight_dirty = true;
        }
        if text_changed {
            entry.node.text = set.text.take().unwrap_or_default();
            entry.measure_dirty = true;
            if let Some(layout) = self.text.layouts.remove(&entry.node.key) {
                // Bounded, should no frame come to free them (a hidden window).
                if self.text.retired.len() >= 20_000 {
                    self.text.retired.clear();
                }
                self.text.retired.push(layout);
            }
            self.text.diff_layouts.remove(&entry.node.key);
            self.dirty.text = true;
            self.dirty.layout = true;
            // Search highlights match over the texts.
            self.highlight_dirty = true;
            changed = true;
        }
        if keeps_simple && let Some(entry) = self.entries.get(key) {
            entry.node.keep_simple_paint(known_simple);
        }
        if changed {
            self.dirty.paint = true;
            if looks || !self.entries[key].inset_only {
                self.mark_paint_changed(key);
            }
        }
        true
    }

    #[cfg_attr(not(any(test, target_arch = "wasm32")), allow(dead_code))]
    pub fn mutate(&mut self, mutations: Vec<TreeMutation>) -> Result<(), String> {
        crate::protocol::validate_mutations(&mutations)?;
        self.mutate_prevalidated(mutations)
    }

    /// `mutate` of a batch `protocol::validate_mutations` passed already: the window's command,
    /// which the bridge validated before sending it.
    pub(crate) fn mutate_prevalidated(
        &mut self,
        mutations: Vec<TreeMutation>,
    ) -> Result<(), String> {
        if mutations.is_empty() {
            return Ok(());
        }
        self.layout_update_ms.get_or_insert(self.motion_time_ms);

        // Validate the resulting hierarchy before touching retained state, so the whole batch
        // is atomic. The tree before it is a valid one: only what the batch changes is checked
        // (the lists it sets, the nodes it moves, creates or removes), never the whole tree.
        // Kept boxed until applied: a node is most of a kilobyte to move.
        let mut creates: Vec<Box<Node>> = Vec::new();
        let mut patches: Vec<Box<Node>> = Vec::new();
        let mut child_updates = HashMap::<String, Vec<String>>::default();
        let mut removes: Vec<String> = Vec::new();
        for mutation in mutations {
            match mutation {
                TreeMutation::Create { node } => creates.push(node),
                TreeMutation::Patch { node } => patches.push(node),
                TreeMutation::Children { id, children } => {
                    if child_updates.contains_key(&id) {
                        return Err(format!("Duplicate children mutation: {id}"));
                    }
                    child_updates.insert(id, children);
                }
                TreeMutation::Remove { id } => removes.push(id),
            }
        }
        let created_count: usize = creates.iter().map(|node| node_count(node)).sum();
        let (remove_keys, removed_roots, parents, reparented) = {
            let mut created = CreatedNodes::default();
            created.nodes.reserve(created_count);
            for node in &creates {
                created.add(node, &self.entries)?;
            }
            let mut patched = HashSet::<&str>::default();
            for node in &patches {
                if created.contains(&node.id) {
                    return Err(format!(
                        "Created node must carry its final properties: {}",
                        node.id
                    ));
                }
                let Some(kind) = self.entries.get(&node.id).map(|entry| &entry.node.kind) else {
                    return Err(format!("Patch references a missing node: {}", node.id));
                };
                if kind != &node.kind {
                    return Err(format!("Patch changes node kind: {}", node.id));
                }
                if !patched.insert(&node.id) {
                    return Err(format!("Duplicate property patch: {}", node.id));
                }
            }
            for id in child_updates.keys() {
                if !self.entries.contains_key(id) && !created.contains(id) {
                    return Err(format!("Children mutation references a missing node: {id}"));
                }
                // Its children came with it: one list per node.
                if created.nested(id) || created.heights.contains_key(id.as_str()) {
                    return Err(format!("Duplicate children mutation: {id}"));
                }
            }
            // The removed nodes by handle: the checks and the layout lists below walk them
            // without their ids.
            let mut remove_keys = HashSet::<NodeKey>::default();
            let mut removed_roots = Vec::with_capacity(removes.len());
            for id in &removes {
                if id == &self.root {
                    return Err("Structural mutations cannot remove the root Window".into());
                }
                if created.contains(id) {
                    return Err(format!(
                        "Mutation batch cannot create and remove the same node: {id}"
                    ));
                }
                match self.entries.key(id) {
                    Some(key) if remove_keys.insert(key) => removed_roots.push(key),
                    _ => {
                        return Err(format!(
                            "Remove references a missing or duplicate node: {id}"
                        ));
                    }
                }
            }
            self.remove_subtrees(&mut remove_keys, &child_updates);
            for id in child_updates
                .keys()
                .chain(patches.iter().map(|node| &node.id))
            {
                if self
                    .entries
                    .key(id)
                    .is_some_and(|key| remove_keys.contains(&key))
                {
                    return Err(format!("Removed node also has another mutation: {id}"));
                }
            }
            if self
                .entries
                .get(&self.root)
                .map(|entry| entry.node.kind.as_str())
                != Some("window")
            {
                return Err("Structural mutation batch must preserve the root Window".into());
            }
            let (parents, reparented) =
                self.validate_structure(&child_updates, &created, &remove_keys, &removed_roots)?;
            (remove_keys, removed_roots, parents, reparented)
        };

        // A `layout` node going to another parent moves from where it shows now: under the
        // scroll and the transforms of what it leaves (a row of a list sliding away becoming a
        // detail page's header). Only the nodes the batch moves to another parent are looked at.
        if !reparented.is_empty() {
            let shown: Vec<(NodeKey, BoxRect)> = reparented
                .into_iter()
                .filter(|key| self.entries[*key].flags.bits & NodeFlags::LAYOUT != 0)
                .map(|key| (key, self.shown_box(key)))
                .collect();
            for (key, shown) in shown {
                // Moved twice before a layout: it showed where the first move took it from.
                self.reparented_shown.entry(key).or_insert(shown);
            }
        }

        let previous_modal = self.active_modal().map(str::to_string);
        let previous_focus = self.focused.clone();

        // Removed first: what the batch creates goes into tables the removed nodes left (no
        // created id is a removed one, and `allocate_key` skips the handles waiting to be freed).
        self.remove_entries(&remove_keys, &removed_roots)?;
        self.entries.reserve(created_count);
        for node in creates {
            let key = self.allocate_key(None);
            self.create_subtree(*node, key);
        }
        for node in patches {
            let previous = self
                .entries
                .take(&node.id)
                .expect("validated patch target exists");
            let children = previous.children.clone();
            let key = previous.node.key;
            self.reconcile_node(*node, key, children, Some(previous), true);
        }
        let structure_changed = !remove_keys.is_empty() || !parents.is_empty();
        for (id, parent) in parents {
            let parent = self.entries.key(parent);
            if let Some(entry) = self.entries.get_mut(id)
                && entry.parent != parent
            {
                entry.parent = parent;
                if !self.layout_hosts.is_empty() && self.layout_hosts.contains(&entry.node.key) {
                    self.layout_hosts_stale = true;
                }
            }
        }
        for (id, children) in child_updates {
            let children: Vec<NodeKey> = children.iter().map(|child| self.key_of(child)).collect();
            let entry = self
                .entries
                .get_mut(&id)
                .expect("validated children target exists");
            if entry.children != children {
                entry.children = children;
                entry.structure_dirty = true;
                let key = entry.node.key;
                self.dirty_entries.insert(key);
                self.highlight_dirty = true;
                self.dirty.layout = true;
                self.dirty.paint = true;
                self.mark_paint_changed(key);
            }
        }
        if structure_changed {
            self.order = std::cell::OnceCell::new();
            self.blocked_dirty = true;
        }
        self.refresh_blocked_subtrees();
        self.prune_images();
        let (modal_changed, restore_focus) =
            self.modal_focus_transition(previous_modal, previous_focus);
        let keyboard = self.focus_visible;
        self.prune_interaction(modal_changed);
        if let Some(id) = restore_focus {
            self.focus_with_visibility(&id, keyboard);
        }
        self.refresh_stacking();
        self.recheck_layout_hosts();
        Ok(())
    }

    /// Checks that the tree a mutation batch leaves is still one tree under the root: every
    /// list it sets holds live nodes once, every node keeps exactly one parent, nothing is left
    /// detached or dangling, no cycle forms and no node lies deeper than 128. Only what the
    /// batch touches is visited. Returns the parent of every node in a list it sets, and the
    /// nodes already in the tree it moves to another parent.
    fn validate_structure<'a>(
        &self,
        child_updates: &'a HashMap<String, Vec<String>>,
        created: &CreatedNodes<'_>,
        remove_keys: &HashSet<NodeKey>,
        removed_roots: &[NodeKey],
    ) -> Result<(HashMap<&'a str, &'a str>, Vec<NodeKey>), String> {
        let alive = |id: &str| {
            created.contains(id)
                || self
                    .entries
                    .key(id)
                    .is_some_and(|key| !remove_keys.contains(&key))
        };
        let mut parents = HashMap::<&'a str, &'a str>::default();
        // Each list holds an id once (`validate_mutations`).
        for (parent, children) in child_updates {
            for child in children {
                if child == &self.root {
                    return Err("Root Window cannot become a child".into());
                }
                if !alive(child) {
                    return Err(format!("Dangling child {child} under {parent}"));
                }
                // A node created inside another has its place there.
                if created.nested(child) {
                    return Err(format!(
                        "Node {child} cannot have two parents: the node it was created in and {parent}"
                    ));
                }
                if let Some(previous) = parents.insert(child.as_str(), parent.as_str()) {
                    return Err(format!(
                        "Node {child} cannot have two parents: {previous} and {parent}"
                    ));
                }
            }
        }
        let current_parent = |id: &str| {
            self.entries
                .get(id)
                .and_then(|entry| self.entries.parent_of(entry))
        };
        // The lists the batch sets that exist already, by handle (a new node keeps no list).
        let updated: HashSet<NodeKey> = child_updates
            .keys()
            .filter_map(|id| self.entries.key(id))
            .collect();
        // A list the batch leaves alone still holds what it held.
        let list_kept =
            |parent: NodeKey| !updated.contains(&parent) && !remove_keys.contains(&parent);
        let mut reparented = Vec::new();
        for (child, parent) in &parents {
            if let Some(entry) = self.entries.get(*child)
                && let Some(current) = entry.parent
                && Some(current) != self.entries.key(parent)
            {
                if list_kept(current) {
                    return Err(format!(
                        "Node {child} cannot have two parents: {} and {parent}",
                        self.entries.id(current)
                    ));
                }
                reparented.push(entry.node.key);
            }
        }
        // A node removed with its parent (`remove_subtrees`) leaves no list behind.
        for &key in removed_roots {
            if let Some(current) = self.entries[key].parent
                && list_kept(current)
            {
                return Err(format!(
                    "Dangling child {} under {}",
                    self.entries.id(key),
                    self.entries.id(current)
                ));
            }
        }
        // Nodes whose list was set without them, and new nodes, need a new place. (A removed
        // node's children are removed too, but for those a list moves: `remove_subtrees`.)
        for &key in &updated {
            for &child in &self.entries[key].children {
                if !remove_keys.contains(&child) && !parents.contains_key(self.entries.id(child)) {
                    return Err(format!(
                        "Structural mutation leaves node detached: {}",
                        self.entries.id(child)
                    ));
                }
            }
        }
        for &id in &created.roots {
            if !parents.contains_key(id) {
                return Err(format!("Structural mutation leaves node detached: {id}"));
            }
        }
        // The nodes that moved or are new: each reaches the root within the depth limit.
        let final_parent =
            |id: &str| -> Option<&str> { parents.get(id).copied().or_else(|| current_parent(id)) };
        // Final depths found walking up, and the nodes whose final subtree was walked down: each
        // moved or new node's whole subtree is checked, whatever order the nodes come in.
        let mut depths: HashMap<&str, usize> = HashMap::default();
        let mut checked: HashSet<&str> = HashSet::default();
        for &id in parents.keys() {
            let moved = created.contains(id) || current_parent(id) != final_parent(id);
            if !moved || checked.contains(id) {
                continue;
            }
            let mut chain: Vec<&str> = Vec::new();
            let mut on_chain: HashSet<&str> = HashSet::default();
            let mut current = id;
            let base = loop {
                if let Some(depth) = depths.get(current) {
                    break *depth;
                }
                if current == self.root {
                    break 0;
                }
                if !on_chain.insert(current) {
                    return Err(format!("Structural mutation creates a cycle at {current}"));
                }
                chain.push(current);
                let Some(parent) = final_parent(current) else {
                    return Err(format!(
                        "Structural mutation leaves node detached: {current}"
                    ));
                };
                current = parent;
            };
            for (steps, node) in chain.iter().rev().enumerate() {
                depths.insert(node, base + steps + 1);
            }
            // What a moved node brings along lies deeper by as much as it moved.
            let mut stack = vec![(id, depths[id])];
            while let Some((node, depth)) = stack.pop() {
                if depth > 128 {
                    return Err("UI tree exceeds depth limit".into());
                }
                if !checked.insert(node) {
                    continue;
                }
                match child_updates.get(node) {
                    Some(children) => {
                        stack.extend(children.iter().map(|child| (child.as_str(), depth + 1)));
                    }
                    None => {
                        if let Some(entry) = self.entries.get(node) {
                            stack.extend(
                                self.entries
                                    .child_ids(entry)
                                    .map(|child| (child, depth + 1)),
                            );
                        } else if let Some(height) = created.heights.get(node)
                            && depth + height > 128
                        {
                            return Err("UI tree exceeds depth limit".into());
                        }
                    }
                }
            }
        }
        Ok((parents, reparented))
    }

    /// Takes a validated batch's removed nodes (`remove_keys`, the subtrees of `roots`) out of
    /// the tree, to be freed after the frame (`retire_frame`).
    fn remove_entries(
        &mut self,
        remove_keys: &HashSet<NodeKey>,
        roots: &[NodeKey],
    ) -> Result<(), String> {
        if remove_keys.is_empty() {
            return Ok(());
        }
        // Bounded, should no frame come to retire them: over the bound, this frame's removed
        // entries go to the slices where the window loop frees them, else they are freed now.
        // What already waits for the slices is not counted: no removal frees what another left
        // (the slices keep it bounded, `release_retired_slice`).
        if self.retired_entries.len() + remove_keys.len() > self.retired_max {
            if self.sliced {
                self.releasing.append(&mut self.retired_entries);
            } else {
                self.release_retired_entries();
            }
        }
        // The layout lists that lose nodes are emptied first (their new lists are set at the
        // next layout): removing each node from a long list one by one searched the list.
        // Only a root's parent stays in the tree.
        let mut emptied = HashSet::<NodeKey>::default();
        for &key in roots {
            if let Some(parent) = self.entries[key].parent
                && !remove_keys.contains(&parent)
                && emptied.insert(parent)
                && let Some(layout_id) = self.entries[parent].layout_id
            {
                self.layout
                    .set_children(layout_id, &[])
                    .map_err(|error| error.to_string())?;
            }
        }
        // A focused node going away leaves its nearest remaining ancestor as where focus last
        // was: keys pressed with nothing focused scroll around it (a virtual list's row
        // scrolled out of its window).
        if let Some(mut key) = self
            .focused
            .as_deref()
            .and_then(|id| self.entries.key(id))
            .filter(|key| remove_keys.contains(key))
        {
            while remove_keys.contains(&key) {
                match self.entries[key].parent {
                    Some(parent) => key = parent,
                    None => break,
                }
            }
            if !remove_keys.contains(&key) {
                self.last_focused = Some(self.entries.id(key).to_string());
                self.focus_gone = true;
            }
        }
        let removed = self.entries.remove_all(remove_keys);
        self.retired_entries.reserve(removed.len());
        for removed in removed {
            let key = removed.node.key;
            let id = removed.node.id.as_str();
            if removed.node.kind == "titlebar" {
                self.index.titlebars.remove(id);
            }
            self.reindex(id, removed.flags, NodeFlags::default());
            // Only texts (and diffs) hold anything in the text engine; forgotten after the
            // frame too (`release_retired_slice`).
            if removed.node.is_text() || removed.node.kind == "diff" {
                self.text_forget.insert(key, removed.node.kind);
                // Not left for the layouts until then to look over (`shape_unshaped`).
                if !self.text.unshaped.is_empty() {
                    self.text.unshaped.remove(&key);
                }
            }
            // A window laying nothing out (parked, minimized) would keep it until it does.
            if !self.dirty_entries.is_empty() {
                self.dirty_entries.remove(&key);
            }
            // Most of these are empty; a removal from one hashes the id all the same.
            if !self.animating.is_empty() {
                self.animating.remove(id);
            }
            if !self.layout_hosts.is_empty() && self.layout_hosts.contains(&key) {
                self.layout_hosts_stale = true;
            }
            if !self.svgs.is_empty() {
                self.svgs.remove(id);
            }
            if !self.canvases.is_empty() {
                self.canvases.remove(id);
            }
            if !self.rich_pending.is_empty() {
                self.forget_rich(id);
            }
            // Out of every list now: freed after the frame (`release_retired_slice`).
            self.retired_entries.push(removed);
        }
        // What the last layout left for after the frame (`finish_deferred_layout`) or out
        // (`defer_offscreen_subtrees`) lays out only what is still in the tree.
        self.highlight_dirty = true;
        self.deferred_boundaries
            .retain(|key| !remove_keys.contains(key));
        self.deferred_texts.retain(|key| !remove_keys.contains(key));
        self.deferred_subtrees
            .retain(|key| !remove_keys.contains(key));
        Ok(())
    }

    /// Takes into `remove_keys` the subtrees of the nodes it holds: a removed node goes with
    /// all it holds, but for the nodes a list of the batch (`child_updates`) moves elsewhere.
    /// Listing every removed node, as a flat batch does, removes the same.
    fn remove_subtrees(
        &self,
        remove_keys: &mut HashSet<NodeKey>,
        child_updates: &HashMap<String, Vec<String>>,
    ) {
        if remove_keys.is_empty() {
            return;
        }
        // By handle: a node created by the batch is in no removed node's list.
        let listed: HashSet<NodeKey> = child_updates
            .values()
            .flatten()
            .filter_map(|id| self.entries.key(id))
            .collect();
        let mut stack: Vec<NodeKey> = remove_keys.iter().copied().collect();
        while let Some(key) = stack.pop() {
            for &child in &self.entries[key].children {
                if remove_keys.contains(&child) || (!listed.is_empty() && listed.contains(&child)) {
                    continue;
                }
                remove_keys.insert(child);
                stack.push(child);
            }
        }
    }

    /// Builds a created node and the children it carries, as `insert` builds a document.
    fn create_subtree(&mut self, mut node: Node, key: NodeKey) {
        let children = std::mem::take(&mut node.children);
        let child_keys: Vec<NodeKey> = children.iter().map(|_| self.allocate_key(None)).collect();
        self.reconcile_node(node, key, child_keys.clone(), None, false);
        for (child, child_key) in children.into_iter().zip(child_keys) {
            self.create_subtree(child, child_key);
            self.entries[child_key].parent = Some(key);
        }
    }

    /// Whether the active modal changed, and the node to give focus back to.
    fn modal_focus_transition(
        &mut self,
        previous_modal: Option<String>,
        previous_focus: Option<String>,
    ) -> (bool, Option<String>) {
        let next_modal = self.active_modal().map(str::to_string);
        if previous_modal == next_modal {
            return (false, None);
        }

        let valid_return = |id: &str| self.entries.contains_key(id);
        match next_modal {
            Some(next) => {
                if let Some(position) = self
                    .modal_focus_returns
                    .iter()
                    .position(|(modal, _)| modal == &next)
                {
                    let closed = self.modal_focus_returns.split_off(position + 1);
                    return (
                        true,
                        closed
                            .into_iter()
                            .rev()
                            .filter_map(|(_, focus)| focus)
                            .find(|id| valid_return(id)),
                    );
                }

                let fallback = previous_focus.filter(|id| valid_return(id)).or_else(|| {
                    self.modal_focus_returns
                        .iter()
                        .rev()
                        .filter_map(|(_, focus)| focus.as_ref())
                        .find(|id| valid_return(id))
                        .cloned()
                });
                self.modal_focus_returns.retain(|(modal, _)| {
                    self.entries
                        .get(modal)
                        .is_some_and(|entry| entry.node.modal)
                });
                self.modal_focus_returns.push((next, fallback));
                (true, None)
            }
            None => {
                let closed = std::mem::take(&mut self.modal_focus_returns);
                (
                    true,
                    closed
                        .into_iter()
                        .rev()
                        .filter_map(|(_, focus)| focus)
                        .find(|id| valid_return(id)),
                )
            }
        }
    }
    /// The current picture of the `<video>` `id` (`None`: it has none any more).
    /// A new size lays the video out again (its natural size); any picture repaints.
    pub(crate) fn set_video_frame(&mut self, id: &str, frame: Option<crate::video::VideoFrame>) {
        let size = frame.as_ref().map(|frame| (frame.width, frame.height));
        let previous = match frame {
            Some(frame) => self.video_frames.insert(id.to_string(), frame),
            None => {
                self.video_display.remove(id);
                self.video_frames.remove(id)
            }
        };
        if previous.map(|frame| (frame.width, frame.height)) != size {
            if let Some(entry) = self.entries.get_mut(id) {
                entry.measure_dirty = true;
                self.dirty_entries.insert(self.key_of(id));
            }
            self.dirty.layout = true;
            self.dirty.full = true;
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }

    /// Device pixels each `<video>` covered when last painted: the decoder scales
    /// pictures read back into memory to it.
    /// Every `<surface>`, its laid-out box in device pixels at `scale` (x, y, width, height),
    /// and whether it asks for a native view and for frames.
    pub(crate) fn surface_boxes(&self, scale: f64) -> Vec<(String, [i32; 4], bool, bool)> {
        if self.index.surfaces.is_empty() {
            return Vec::new();
        }
        let pixels = |length: f64| (length * scale).round() as i32;
        // Layout rounds to whole layout pixels: at a fractional scale a box reaching the
        // window's right or bottom edge can be painted up to a fraction of a device pixel past
        // it (2560 px at 1.5 is 1706.67, laid out as 1707: 2560.5), into a pixel the window
        // does not have. Such a box reaches the edge from where it is painted, and no further.
        let (x, y, width, height) = self.viewport;
        let length = |start: f64, end: f64, scrolled: f64, window_end: f32| {
            let length = pixels(end - start);
            let edge = f64::from(pixels(f64::from(window_end)));
            let (shown_start, shown_end) = ((start - scrolled) * scale, (end - scrolled) * scale);
            if shown_end > edge && shown_end < edge + 1.0 {
                length.min((edge - shown_start).ceil() as i32)
            } else {
                length
            }
        };
        self.entries
            .iter()
            .filter(|(_, entry)| entry.node.kind == "surface")
            .map(|(id, entry)| {
                let rect = entry.rect;
                let scrolled = self.ancestor_scroll_offset(entry.node.key);
                (
                    id.clone(),
                    [
                        pixels(rect.x0),
                        pixels(rect.y0),
                        length(rect.x0, rect.x1, scrolled.x, x + width).max(0),
                        length(rect.y0, rect.y1, scrolled.y, y + height).max(0),
                    ],
                    entry.node.native,
                    entry.node.extra().frames,
                )
            })
            .collect()
    }

    /// Whether the last paint drew `<surface>` `id` (false before the first paint).
    pub(crate) fn surface_painted(&self, id: &str) -> bool {
        self.surface_painted.contains(id)
    }

    /// The last picture a `<surface>`'s producer presented (`None`: the surface is gone).
    /// `flipped`: the picture's first row is its bottom (OpenGL's origin). A new picture
    /// repaints the surface alone: a `<surface>` is painted afresh every frame (it is not a
    /// retained kind), and the rest of the tree is reused.
    pub(crate) fn set_surface_frame(&mut self, id: &str, frame: Option<ImageData>, flipped: bool) {
        match frame {
            Some(frame) => {
                self.surface_frames.insert(id.to_string(), (frame, flipped));
            }
            None => {
                self.surface_frames.remove(id);
                self.dirty.full_paint = true;
            }
        }
        self.dirty.paint = true;
    }

    /// The `<scene>` nodes, by id.
    pub(crate) fn scene_ids(&self) -> impl Iterator<Item = &String> {
        self.index.scenes.iter()
    }

    /// The picture a `<scene>` shows in its box (`None`: nothing). A picture with the same
    /// pixels (a GPU texture drawn again in place) asks for a frame without a repaint.
    #[cfg(feature = "scene3d")]
    pub(crate) fn set_scene_frame(&mut self, id: &str, frame: Option<ImageData>) {
        let same = match (&frame, self.scene_frames.get(id)) {
            (Some(next), Some(current)) => {
                next.data.id() == current.data.id()
                    && (next.width, next.height) == (current.width, current.height)
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        match frame {
            Some(frame) => {
                self.scene_frames.insert(id.to_string(), frame);
            }
            None => {
                self.scene_frames.remove(id);
            }
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }

    #[cfg(all(test, feature = "scene3d"))]
    pub(crate) fn scene_frame(&self, id: &str) -> Option<&ImageData> {
        self.scene_frames.get(id)
    }

    /// The `<scene>` under the pointer and the pointer in its box (logical px, scroll and
    /// transforms applied).
    pub(crate) fn scene_at_pointer(&self) -> Option<(String, f64, f64)> {
        if self.index.scenes.is_empty() {
            return None;
        }
        self.hover_path()
            .into_iter()
            .rev()
            .find(|id| self.index.scenes.contains(id))
            .map(|id| {
                let (x, y) = self.pointer_in_transformed(&id);
                (id, x, y)
            })
    }

    /// The pointer in `id`'s box (logical px) as hit testing finds it: undone by the transforms
    /// of the box and of its ancestors up to the portal holding it.
    fn pointer_in_transformed(&self, id: &str) -> (f64, f64) {
        let Some(entry) = self.entries.get(id) else {
            return (0.0, 0.0);
        };
        let mut chain = vec![entry.node.key];
        let mut parent = entry.parent.filter(|_| !entry.node.portal);
        while let Some(key) = parent {
            chain.push(key);
            let ancestor = &self.entries[key];
            parent = ancestor.parent.filter(|_| !ancestor.node.portal);
        }
        let mut mouse = vello::kurbo::Point::from(self.mouse);
        for key in chain.into_iter().rev() {
            let offset = self.ancestor_scroll_offset(key);
            if let Some(transform) = self.node_transform(&self.entries[key].node.id, offset) {
                mouse = transform.inverse() * mouse;
            }
        }
        let offset = self.ancestor_scroll_offset(id);
        (
            mouse.x - (entry.rect.x0 - offset.x),
            mouse.y - (entry.rect.y0 - offset.y),
        )
    }

    pub(crate) fn video_display_sizes(&self) -> &HashMap<String, (u32, u32)> {
        &self.video_display
    }

    /// Whether the last paint drew video `id` (false before the first paint).
    pub(crate) fn video_painted(&self, id: &str) -> bool {
        self.video_painted.contains(id)
    }

    /// A new picture of a video the last paint did not draw (scrolled away, clipped
    /// out, hidden): recorded without a repaint, as browsers skip painting video
    /// off screen. The next paint that reaches it shows the latest picture. False
    /// when it must paint (the first picture, a new size, nothing painted yet).
    pub(crate) fn set_video_frame_unseen(
        &mut self,
        id: &str,
        frame: &crate::video::VideoFrame,
    ) -> bool {
        if self.paints == 0 || self.video_painted.contains(id) {
            return false;
        }
        match self.video_frames.get_mut(id) {
            Some(current) if current.width == frame.width && current.height == frame.height => {
                *current = frame.clone();
                true
            }
            _ => false,
        }
    }

    /// A new picture shown by its own composition layer: recorded without a repaint
    /// (the UI frame has a hole there). False when the size changed: lay out and paint.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn set_video_frame_layered(
        &mut self,
        id: &str,
        frame: crate::video::VideoFrame,
    ) -> bool {
        match self.video_frames.get_mut(id) {
            Some(current) if current.width == frame.width && current.height == frame.height => {
                *current = frame;
                true
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn video_frame(&self, id: &str) -> Option<&crate::video::VideoFrame> {
        self.video_frames.get(id)
    }

    fn prune_svgs(&mut self) {
        self.svgs.retain(|id, _| {
            self.entries
                .get(id)
                .is_some_and(|entry| entry.node.kind == "svg")
        });
        let entries = &self.entries;
        self.canvases.retain(|id| {
            entries
                .get(id)
                .is_some_and(|entry| entry.node.kind == NodeKind::Canvas)
        });
    }

    /// The window's colour scheme, which `prefers-color-scheme` in SVGs reads: the SVGs that
    /// ask for it paint again (each scheme's look is kept), no others.
    pub(crate) fn set_color_scheme(&mut self, dark: bool) {
        if self.dark_scheme == dark {
            return;
        }
        self.dark_scheme = dark;
        let mut changed: Vec<String> = self
            .svgs
            .iter()
            .filter(|(_, scene)| scene.follows_scheme())
            .map(|(id, _)| id.clone())
            .collect();
        if self.svg_images.values().any(|scene| scene.follows_scheme()) {
            changed.extend(
                self.image_ids
                    .iter()
                    .filter(|id| {
                        self.entries.get(*id).is_some_and(|entry| {
                            image_cache_key(&entry.node)
                                .and_then(|key| self.svg_images.get(key))
                                .is_some_and(|scene| scene.follows_scheme())
                        })
                    })
                    .cloned(),
            );
        }
        for id in &changed {
            self.mark_paint_changed(id.as_str());
        }
        if !changed.is_empty() {
            self.dirty.paint = true;
        }
    }
    fn virtual_rows(&self, list_id: &str) -> Option<Vec<(String, String)>> {
        let list = self.entries.get(list_id)?;
        let metadata = list.node.extra().virtual_list.as_ref()?;
        let content_id = list.children.first()?;
        let content = self.entries.get(content_id)?;
        let first_row = usize::from(metadata.window_start > 0);
        let row_count = metadata.rendered_keys.len();
        if content.children.len() < first_row + row_count {
            return None;
        }
        Some(
            metadata
                .rendered_keys
                .iter()
                .cloned()
                .zip(
                    content.children[first_row..first_row + row_count]
                        .iter()
                        .map(|&row| self.entries.id(row).to_string()),
                )
                .collect(),
        )
    }

    fn virtual_parked_row(&self, list_id: &str) -> Option<(String, String)> {
        let list = self.entries.key(list_id)?;
        let row = self.virtual_parked_row_key(list)?;
        let metadata = self.entries[list].node.extra().virtual_list.as_ref()?;
        Some((
            metadata.retained_key.clone()?,
            self.entries.id(row).to_string(),
        ))
    }

    /// The handle of the row a list keeps parked (its `retainedKey`'s), if it keeps one.
    fn virtual_parked_row_key(&self, list: NodeKey) -> Option<NodeKey> {
        let list = self.entries.get(list)?;
        let metadata = list.node.extra().virtual_list.as_ref()?;
        metadata.retained_key.as_ref()?;
        let content = self.entries.get(*list.children.first()?)?;
        let index = usize::from(metadata.window_start > 0)
            + metadata.rendered_keys.len()
            + usize::from(metadata.window_end < metadata.item_count);
        content.children.get(index).copied()
    }

    pub(crate) fn is_virtual_parked(&self, id: &str) -> bool {
        // This runs for every painted text: no list, no walk.
        if self.index.virtual_lists.is_empty() {
            return false;
        }
        let Some(mut current) = self.entries.key(id) else {
            return false;
        };
        loop {
            let Some(parent) = self.entries.get(current).and_then(|entry| entry.parent) else {
                return false;
            };
            if let Some(list) = self.entries.get(parent).and_then(|entry| entry.parent)
                && self.virtual_parked_row_key(list) == Some(current)
            {
                return true;
            }
            current = parent;
        }
    }

    fn focused_virtual_row(&self) -> Option<(String, String)> {
        let mut current = self.focused.clone()?;
        loop {
            let parent_id = self.entries.get(&current)?.parent?;
            if let Some(list_id) = self
                .entries
                .get(parent_id)
                .and_then(|entry| self.entries.parent_of(entry))
                && self
                    .entries
                    .get(list_id)
                    .and_then(|entry| entry.node.extra().virtual_list.as_ref())
                    .is_some()
            {
                if let Some((key, _)) = self
                    .virtual_rows(list_id)
                    .and_then(|rows| rows.into_iter().find(|(_, row_id)| row_id == &current))
                {
                    return Some((list_id.to_string(), key));
                }
                if let Some((key, row_id)) = self.virtual_parked_row(list_id)
                    && row_id == current
                {
                    return Some((list_id.to_string(), key));
                }
            }
            current = self.entries.id(parent_id).to_string();
        }
    }

    fn sync_virtual_focus(&mut self) {
        let next = self.focused_virtual_row();
        let previous = self.virtual_focus.clone();
        if previous == next {
            return;
        }
        if let Some((previous_list, _)) = &previous
            && next
                .as_ref()
                .is_none_or(|(next_list, _)| next_list != previous_list)
        {
            self.pending_interaction_events
                .push(Event::VirtualListFocus(VirtualListFocus {
                    id: previous_list.clone(),
                    key: None,
                }));
        }
        if let Some((list_id, key)) = &next {
            self.pending_interaction_events
                .push(Event::VirtualListFocus(VirtualListFocus {
                    id: list_id.clone(),
                    key: Some(key.clone()),
                }));
        }
        self.virtual_focus = next;
    }
    fn current_virtual_anchor(&self, list_id: &str) -> Option<VirtualRowAnchor> {
        let list = self.entries.get(list_id)?;
        let metadata = list.node.extra().virtual_list.as_ref()?;
        if list.rect.height() <= 0.0 {
            return None;
        }
        let rows = self.virtual_rows(list_id)?;
        let viewport_top = list.rect.y0 + list.scroll;
        let viewport_bottom = list.rect.y1 + list.scroll;
        let edge = if metadata.alignment == "bottom" {
            VirtualAnchorEdge::Bottom
        } else {
            VirtualAnchorEdge::Top
        };
        let (_, row_id) = match edge {
            VirtualAnchorEdge::Top => rows
                .iter()
                .find(|(_, row_id)| {
                    self.entries.get(row_id).is_some_and(|row| {
                        row.rect.height() > 0.0 && row.rect.y1 > viewport_top + 1e-6
                    })
                })
                .or_else(|| rows.last())?,
            VirtualAnchorEdge::Bottom => rows
                .iter()
                .rev()
                .find(|(_, row_id)| {
                    self.entries.get(row_id).is_some_and(|row| {
                        row.rect.height() > 0.0 && row.rect.y0 < viewport_bottom - 1e-6
                    })
                })
                .or_else(|| rows.first())?,
        };
        let row = self.entries.get(row_id)?;
        (row.rect.height() > 0.0).then(|| VirtualRowAnchor {
            row_id: row_id.clone(),
            viewport_delta: match edge {
                VirtualAnchorEdge::Top => row.rect.y0 - viewport_top,
                VirtualAnchorEdge::Bottom => row.rect.y1 - viewport_bottom,
            },
            edge,
        })
    }
    fn refresh_virtual_anchor(&mut self, list_id: &str) {
        let anchor = self.current_virtual_anchor(list_id);
        if let Some(list) = self.entries.get_mut(list_id)
            && (anchor.is_some() || list.rare.is_some())
        {
            let rare = list.rare_mut();
            rare.virtual_anchor = anchor;
            rare.virtual_initial_layout = false;
        }
    }
    fn refresh_virtual_anchors(&mut self) {
        let lists: Vec<String> = self.index.virtual_lists.iter().cloned().collect();
        for list_id in lists {
            self.refresh_virtual_anchor(&list_id);
        }
    }
    fn restore_virtual_anchors(&mut self) {
        // The list End took to its end stays there while it was left there; on its way, the
        // ease heads for the end itself.
        let easing_to_end = self.key_end.as_ref().is_some_and(|(id, _)| {
            self.scroll_animations
                .get(id)
                .is_some_and(|animation| animation.to_end)
        });
        let mut following_end = self
            .key_end
            .as_ref()
            .filter(|(id, at)| {
                !easing_to_end
                    && self
                        .entries
                        .get(id)
                        .is_some_and(|entry| (entry.scroll - at).abs() <= 0.5)
            })
            .map(|(id, _)| id.clone());
        if following_end.is_none() && !easing_to_end {
            self.key_end = None;
        }
        let lists: Vec<VirtualListRestore> = self
            .index
            .virtual_lists
            .iter()
            .filter_map(|list_id| {
                let entry = self.entries.get(list_id)?;
                let metadata = entry.node.extra().virtual_list.as_ref()?;
                Some(VirtualListRestore {
                    list_id: list_id.clone(),
                    anchor: entry.virtual_anchor().cloned(),
                    following_tail: entry.virtual_following_tail()
                        || following_end.as_ref() == Some(list_id),
                    initial_layout: entry.virtual_initial_layout(),
                    bottom_aligned: metadata.alignment == "bottom",
                    scroll_request: metadata
                        .scroll_request
                        .as_ref()
                        .filter(|request| request.generation > entry.virtual_scroll_generation())
                        .cloned(),
                })
            })
            .collect();
        for VirtualListRestore {
            list_id,
            anchor,
            following_tail,
            initial_layout,
            bottom_aligned,
            scroll_request,
        } in lists
        {
            // A scrollToItem takes the list away from End's trip, as a wheel or a drag does.
            if scroll_request.is_some()
                && self.key_end.as_ref().is_some_and(|(id, _)| *id == list_id)
            {
                self.key_end = None;
                following_end = None;
            }
            let Some(list) = self.entries.get(&list_id) else {
                continue;
            };
            let desired = if let Some(request) = &scroll_request {
                request.offset
            } else if following_tail || (initial_layout && bottom_aligned) {
                list.scroll_max
            } else if let Some(anchor) = anchor {
                let Some(row) = self.entries.get(&anchor.row_id) else {
                    continue;
                };
                match anchor.edge {
                    VirtualAnchorEdge::Top => row.rect.y0 - list.rect.y0 - anchor.viewport_delta,
                    VirtualAnchorEdge::Bottom => row.rect.y1 - list.rect.y1 - anchor.viewport_delta,
                }
            } else {
                continue;
            };
            let next = desired.clamp(0.0, list.scroll_max);
            let changed = (next - list.scroll).abs() > 1e-6;
            let (from, scroll_x, max_x, max_y) = (
                list.scroll,
                list.scroll_x - rtl_scroll_shift(list),
                list.scroll_max_x,
                list.scroll_max,
            );
            let list = self.entries.get_mut(&list_id).unwrap();
            if let Some(request) = &scroll_request {
                if request.smooth && changed {
                    let rare = list.rare_mut();
                    rare.virtual_scroll_generation = request.generation;
                    rare.virtual_following_tail = false;
                    // Longer trips take longer, within what still reads as one gesture.
                    let duration_ms = (300.0 + (next - from).abs().sqrt() * 6.0).min(900.0);
                    let animation = ScrollAnimation::smooth(
                        self.scroll_animations.get(&list_id),
                        self.motion_time_ms,
                        from,
                        next,
                        duration_ms,
                    );
                    self.scroll_animations.insert(list_id.clone(), animation);
                    continue;
                }
                self.scroll_animations.remove(&list_id);
            }
            list.scroll = next;
            if let Some(request) = &scroll_request {
                let following_tail = list
                    .node
                    .extra()
                    .virtual_list
                    .as_ref()
                    .is_some_and(|metadata| metadata.follow_tail)
                    && (next - max_y).abs() <= 0.5;
                let rare = list.rare_mut();
                rare.virtual_scroll_generation = request.generation;
                rare.virtual_following_tail = following_tail;
            }
            if changed {
                self.dirty.paint = true;
                self.dirty.full_paint = true;
                self.hover_after_scroll = true;
            } else if next != from {
                // Moved too little to report, but moved: painted where it is now, as a whole
                // layout paints everything (a layout within boundaries does not).
                self.dirty.full_paint = true;
            }
            if !changed && scroll_request.is_none() {
                continue;
            }
            // A scrollToItem lands, or rows changed height around the anchor.
            let source = if scroll_request.is_some() {
                "program"
            } else {
                "layout"
            };
            self.pending_layout_events.push(
                Frequent::Scroll {
                    id: list_id,
                    offset: next,
                    max: max_y,
                    offset_x: scroll_x,
                    offset_y: next,
                    max_x,
                    max_y,
                    source,
                }
                .into(),
            );
        }
        // Once the last rows are rendered, the end is no estimate: End's trip is over.
        if let Some(id) = following_end
            && let Some(scroll) = self.entries.get(&id).map(|list| list.scroll)
        {
            self.key_end_arrived(&id, scroll);
        }
    }
    fn measure_virtual_rows(&mut self) {
        let active: HashSet<String> = self.index.virtual_lists.clone();
        self.virtual_measurements
            .retain(|id, _| active.contains(id));

        for list_id in active {
            let Some(rows) = self.virtual_rows(&list_id) else {
                continue;
            };
            let measured: Vec<(String, f64)> = rows
                .into_iter()
                .filter_map(|(key, row_id)| {
                    let height = self.entries.get(&row_id)?.rect.height();
                    (height.is_finite() && height > 0.0).then_some((key, height))
                })
                .collect();
            let cache = self
                .virtual_measurements
                .entry(list_id.clone())
                .or_default();
            let mut changed = Vec::new();
            for (key, height) in measured {
                if cache
                    .get(&key)
                    .is_some_and(|previous| (previous - height).abs() <= 0.25)
                {
                    continue;
                }
                if !cache.contains_key(&key)
                    && cache.len() >= MAX_VIRTUAL_MEASUREMENTS_PER_LIST
                    && let Some(oldest) = cache.keys().next().cloned()
                {
                    cache.remove(&oldest);
                }
                cache.insert(key.clone(), height);
                changed.push(RowHeight { height, key });
            }
            if !changed.is_empty() {
                self.pending_layout_events
                    .push(Event::VirtualListLayout(VirtualListRows {
                        id: list_id,
                        items: changed,
                    }));
            }
        }
    }
    pub fn take_layout_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.pending_layout_events)
    }

    pub fn take_interaction_events(&mut self) -> Vec<Event> {
        self.note_selection_change();
        if self.ime_ended.is_empty() {
            return std::mem::take(&mut self.pending_interaction_events);
        }
        let mut events = std::mem::take(&mut self.ime_ended);
        events.append(&mut self.pending_interaction_events);
        events
    }
    pub fn compute(&mut self, width: f32, height: f32) -> Result<(), String> {
        self.land_rich();
        // What the last frame left offscreen goes first: this layout starts from a whole tree.
        self.finish_deferred_layout()?;
        self.finish_highlighted_subtrees()?;
        // Outside the frame loop (an inspection, a hidden window) every box is laid out.
        if !self.defer_offscreen {
            self.finish_deferred_subtrees(std::time::Duration::MAX)?;
        }
        self.compute_layout(width, height)?;
        if !self.scroll_requests.is_empty() {
            let held = self.rich_scrolls_to_hold();
            self.apply_scroll_requests();
            self.hold_rich_scrolls(held);
        }
        self.reveal_canvas_boxes();
        // Subtrees a layout left out lay out once this layout, a scroll or a `scrollTo` brings
        // them near the window: before anything paints or hit-tests them.
        if self.defer_offscreen && !self.finish_near_deferred_subtrees(width, height)? {
            self.undefer_subtrees();
            self.dirty.full = true;
            self.dirty.layout = true;
            self.compute_layout(width, height)?;
        }
        if self.pending_roving.is_some() {
            self.resolve_pending_roving();
        }
        let update_ms = self.layout_update_ms.take();
        let resized = self.layout_motion_size.replace((width, height)) != Some((width, height));
        if !self.layout_moves.is_empty() {
            self.animate_layout_moves(update_ms.filter(|_| !resized));
        }
        if !self.reparented_shown.is_empty() {
            self.reparented_shown.clear();
        }
        // A `scrollTo` or a layout clamp moved content under the pointer.
        let events = self.hover_scrolled_content();
        self.pending_layout_events.extend(events);
        Ok(())
    }

    /// FLIP for `layout` nodes the layout moved: each is laid out in its new box already and
    /// paints from where it was, moved (`node_transform`) and sized (`painted_rect`) by its
    /// `layout` track toward that box. The track holds the box (x, y, width, height) with x and
    /// y from the nearest `layout` ancestor's laid-out origin (the window's without one): that
    /// ancestor's own motion carries what it holds, so a child moves only by its own change in
    /// it. The moves of an update start when it came (`started`); a move no update made (a
    /// resized window, as a page does, another box's transition, a font) starts none, and a
    /// running one goes on toward the box, moved with it.
    fn animate_layout_moves(&mut self, started: Option<f64>) {
        let moves = std::mem::take(&mut self.layout_moves);
        let was: HashMap<NodeKey, BoxRect> = moves.iter().copied().collect();
        // Moved to another parent: it starts where it showed, that box put under the scroll and
        // the transforms of where it is now.
        let starts: HashMap<NodeKey, BoxRect> = if self.reparented_shown.is_empty() {
            HashMap::default()
        } else {
            moves
                .iter()
                .filter_map(|(key, _)| {
                    let shown = self.reparented_shown.get(key)?;
                    self.entries.get(*key)?;
                    let transform = self.ancestors_transform(*key, false).inverse();
                    let start =
                        transform.transform_rect_bbox(*shown) + self.ancestor_scroll_offset(*key);
                    Some((*key, start))
                })
                .collect()
        };
        let now_ms = self.motion_time_ms;
        for (key, before) in moves {
            let Some(entry) = self.entries.get(key) else {
                continue;
            };
            if entry.flags.bits & NodeFlags::LAYOUT == 0 {
                continue;
            }
            // A move it was making goes on from where it shows.
            let start = starts.get(&key).copied();
            let shift = start
                .map(|start| start.origin() - before.origin())
                .filter(|shift| *shift != Vec2::ZERO);
            let before = start.unwrap_or(before);
            let shifted = shift.and_then(|shift| Some(entry.motion("layout")?.shifted(shift)));
            let mut anchor = entry.parent;
            while let Some(parent) = anchor
                && self.entries[parent].flags.bits & NodeFlags::LAYOUT == 0
            {
                anchor = self.entries[parent].parent;
            }
            // Where the anchor starts: a box that came with it keeps its place in it, one that
            // came from elsewhere is placed against where the anchor shows.
            let anchor_start = |parent: NodeKey| {
                start
                    .and_then(|_| starts.get(&parent))
                    .or_else(|| was.get(&parent))
                    .copied()
            };
            let (anchor_was, anchor_now) = anchor.map_or((Vec2::ZERO, Vec2::ZERO), |parent| {
                let now = self.entries[parent].rect.origin().to_vec2();
                (
                    anchor_start(parent).map_or(now, |rect| rect.origin().to_vec2()),
                    now,
                )
            });
            let relative = |rect: BoxRect, anchor: Vec2| {
                vec![
                    (rect.x0 - anchor.x) as f32,
                    (rect.y0 - anchor.y) as f32,
                    rect.width() as f32,
                    rect.height() as f32,
                ]
            };
            let to = relative(entry.rect, anchor_now);
            let running = shifted.as_ref().or_else(|| entry.motion("layout"));
            let track = match started {
                None => match running {
                    Some(running) if running.to != to => Some(running.rebased(&to)),
                    _ => continue,
                },
                Some(start) => layout_transition(&entry.node)
                    .and_then(|config| match running {
                        Some(running) => {
                            MotionTrack::retarget(running, "layout", to, start, config, false)
                        }
                        None => MotionTrack::new(
                            "layout",
                            relative(before, anchor_was),
                            to,
                            start,
                            config,
                            false,
                        ),
                    })
                    .and_then(|mut track| {
                        let (current, done) = track.value_at(now_ms);
                        track.current = current;
                        (!done).then_some(track)
                    }),
            };
            let id = entry.node.id.clone();
            let entry = &mut self.entries[key];
            match track {
                Some(track) => {
                    entry.rare_mut().motions.insert("layout".into(), track);
                    self.animating.insert(id);
                }
                None => {
                    let Some(rare) = entry.rare.as_deref_mut() else {
                        continue;
                    };
                    if rare.motions.remove("layout").is_none() {
                        continue;
                    }
                    if rare.motions.is_empty() {
                        self.animating.remove(&id);
                    }
                }
            }
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        self.refresh_layout_hosts();
    }

    /// After a tree change, should it have left `layout_hosts` stale.
    fn recheck_layout_hosts(&mut self) {
        if self.layout_hosts_stale {
            self.refresh_layout_hosts();
        }
    }

    /// `layout_hosts` for the `layout` tracks running now.
    fn refresh_layout_hosts(&mut self) {
        self.layout_hosts_stale = false;
        self.layout_hosts.clear();
        for id in &self.animating {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            if entry.motion("layout").is_none() {
                continue;
            }
            let mut next = Some(entry.node.key);
            while let Some(key) = next
                && self.layout_hosts.insert(key)
            {
                next = self.entries[key].parent;
            }
        }
    }

    /// Where the box paints: laid out, or as much larger or smaller as a running `layout`
    /// track has it still (its content keeps the laid-out size and is not scaled).
    fn painted_rect(entry: &Entry) -> BoxRect {
        match entry.motion("layout") {
            Some(track) if track.current.len() == 4 => BoxRect::from_origin_size(
                entry.rect.origin(),
                (
                    (entry.rect.width() + f64::from(track.current[2] - track.to[2])).max(0.0),
                    (entry.rect.height() + f64::from(track.current[3] - track.to[3])).max(0.0),
                ),
            ),
            _ => entry.rect,
        }
    }

    /// Where `key`'s laid-out box shows: under the scroll and the transforms of its ancestors
    /// (`ancestors_transform` with their `layout` moves), as hit testing finds it.
    fn shown_box(&self, key: NodeKey) -> BoxRect {
        let laid = self.entries[key].rect - self.ancestor_scroll_offset(key);
        self.ancestors_transform(key, true)
            .transform_rect_bbox(laid)
    }

    /// The transforms of `key`'s ancestors up to the portal holding it, combined: what takes
    /// its box as it paints (scrolled) to where it shows. `layout_motion`: with the moves
    /// running `layout` tracks give them (`node_transform`).
    fn ancestors_transform(&self, key: NodeKey, layout_motion: bool) -> Affine {
        let mut transform = Affine::IDENTITY;
        if self.animating.is_empty() && self.transformed.is_empty() {
            return transform;
        }
        let entry = &self.entries[key];
        let mut parent = entry.parent.filter(|_| !entry.node.portal);
        while let Some(key) = parent {
            let ancestor = &self.entries[key];
            let offset = self.ancestor_scroll_offset(key);
            let own = if layout_motion {
                self.node_transform(&ancestor.node.id, offset)
            } else {
                self.own_transform(&ancestor.node.id, ancestor, offset, false)
            };
            if let Some(own) = own {
                transform = own * transform;
            }
            parent = ancestor.parent.filter(|_| !ancestor.node.portal);
        }
        transform
    }

    /// How far a running `layout` track has the box from where it is laid out.
    fn layout_shift(entry: &Entry) -> Option<Vec2> {
        let track = entry.motion("layout")?;
        let shift = Vec2::new(
            f64::from(track.current[0] - track.to[0]),
            f64::from(track.current[1] - track.to[1]),
        );
        (shift != Vec2::ZERO).then_some(shift)
    }

    /// DOM `scrollTo` on a scroll area (or a textarea, code block): queued until the next
    /// layout, so a request sent with the update that grew the content reaches its new end.
    pub fn request_scroll_to(
        &mut self,
        id: &str,
        x: Option<crate::protocol::ScrollX>,
        y: Option<f64>,
        smooth: bool,
    ) -> Result<(), String> {
        if matches!(x, Some(crate::protocol::ScrollX::Offset(x)) if x.is_nan())
            || y.is_some_and(|y| y.is_nan())
        {
            return Err("scrollTo offsets must be numbers".into());
        }
        self.scroll_requests.push((id.to_string(), x, y, smooth));
        // A frame runs `compute`, which applies it.
        self.dirty.paint = true;
        Ok(())
    }

    fn apply_scroll_requests(&mut self) {
        for (id, x, y, smooth) in std::mem::take(&mut self.scroll_requests) {
            // Not on screen (another page, a collapsed panel): nowhere to scroll.
            let Some(entry) = self.entries.get(&id) else {
                continue;
            };
            if let Some(latch) = &self.wheel_latch
                && latch
                    .iter()
                    .zip(self.wheel_moved)
                    .any(|(area, moved)| moved && area.as_ref() == Some(&id))
                && !self.fling_taken.contains(&id)
            {
                self.fling_taken.push(id.clone());
            }
            // CSS `scrollLeft` from the start edge: the right one right to left (`rtl_scroll_shift`).
            let next_x = match x {
                None => entry.scroll_x,
                Some(crate::protocol::ScrollX::Edge(_)) => {
                    entry.scroll_max_x - rtl_scroll_shift(entry)
                }
                Some(crate::protocol::ScrollX::Offset(x)) => x + rtl_scroll_shift(entry),
            }
            .clamp(0.0, entry.scroll_max_x);
            let next_y = y.unwrap_or(entry.scroll).clamp(0.0, entry.scroll_max);
            let from = entry.scroll;
            let running = self.scroll_animations.remove(&id);
            let mut events = if smooth && (next_y - from).abs() > 1e-6 {
                let events = self.scroll_to_2d(&id, next_x, from);
                let duration_ms = (300.0 + (next_y - from).abs().sqrt() * 6.0).min(900.0);
                let animation = ScrollAnimation::smooth(
                    running.as_ref(),
                    self.motion_time_ms,
                    from,
                    next_y,
                    duration_ms,
                );
                self.scroll_animations.insert(id, animation);
                events
            } else {
                self.scroll_to_2d(&id, next_x, next_y)
            };
            for event in &mut events {
                event.set_scroll_source("program");
            }
            self.pending_layout_events.extend(events);
        }
    }

    fn compute_layout(&mut self, width: f32, height: f32) -> Result<(), String> {
        if !self.dirty.layout && !self.dirty.text {
            if self.highlight_dirty {
                self.resolve_highlights();
                self.highlight_dirty = false;
            }
            return Ok(());
        }
        // The idle work on what is left out waits until updates stop coming.
        if !self.deferred_subtrees.is_empty() {
            self.deferred_subtrees_at = Some(std::time::Instant::now());
        }
        if !self.dirty.full
            && !self.dirty.text
            && self.laid_out_size == Some((width, height))
            && self.move_placed_nodes()?
        {
            self.layouts += 1;
            self.dirty.layout = false;
            self.dirty.paint = true;
            return Ok(());
        }
        // Not while subtrees are left out: a boundary found inside one would lay out against a
        // parent never laid out.
        if self.defer_offscreen
            && !self.dirty.full
            && self.laid_out_size == Some((width, height))
            && self.deferred_subtrees.is_empty()
        {
            self.defer_offscreen_texts(width, height);
        }
        let pending = self.mark_dirty_paths_pending();
        let stable_text = if !self.dirty.full && self.laid_out_size == Some((width, height)) {
            self.stretched_text_line()
        } else {
            None
        };
        self.prepare_dirty_texts(&pending);
        if let Some((id, layout_id, width, height)) = stable_text {
            let (new_width, new_height) = self.text.measure(id, None);
            if new_width <= width && new_height == height {
                // It keeps its box, but Taffy's cached measurements of the old text would size
                // it in a later layout at another width.
                self.layout
                    .mark_dirty(layout_id)
                    .map_err(|e| e.to_string())?;
                self.entries[id].measure_dirty = false;
            }
        }
        if !self.dirty.full && self.laid_out_size == Some((width, height)) {
            self.settle_same_size_texts(&pending);
        }
        if !self.dirty.full
            && self.laid_out_size == Some((width, height))
            && self.compute_within_boundaries(&pending)?
        {
            self.layouts += 1;
            self.dirty.layout = false;
            self.dirty.text = false;
            self.dirty.paint = true;
            self.prune_dirty_entries();
            return Ok(());
        }
        // The whole tree lays out: the texts left for after the frame are part of it.
        self.prepare_deferred_texts();
        let laid_out = self.laid_out_size.take();
        let relayout = laid_out.is_some();
        // What was left out stays out where it still may (`defer_new_subtrees`), as new
        // subtrees do, even where its parent changed: a keystroke's update does not lay out a
        // mount's every row.
        let left_out = self.deferred_subtrees.clone();
        self.undefer_subtrees();
        if self.defer_offscreen
            && relayout
            && self.defer_offscreen_subtrees(width, height, laid_out != Some((width, height)))
        {
            self.created_subtrees = Some(left_out);
        }
        let root_key = self.root_key();
        let root = self.build_layout(root_key, Some((width, height)));
        let created = self.created_subtrees.take();
        let root = root?;
        if let Some(created) = created {
            self.defer_new_subtrees(created);
        }
        self.shape_unshaped(false);
        // Every change was marked (`dirty_entries`): none is left out of the build.
        #[cfg(test)]
        assert!(
            self.entries.values().all(|entry| {
                !(entry.layout_dirty || entry.structure_dirty || entry.measure_dirty)
                    && entry.layout_id.is_some()
            }),
            "a change never reached the layout tree"
        );
        self.prune_dirty_entries();
        self.compute_from_root(root, width, height)?;
        self.positions(
            root_key,
            (f64::from(self.viewport.0), f64::from(self.viewport.1)),
        )?;
        self.positions_stale = false;
        #[cfg(test)]
        {
            self.whole_layouts += 1;
        }
        // What the layout moved near the window lays out now.
        if !self.finish_near_deferred_subtrees(width, height)? {
            self.undefer_subtrees();
            return self.compute_layout(width, height);
        }
        self.restore_virtual_anchors();
        self.measure_virtual_rows();
        self.refresh_virtual_anchors();
        self.ensure_focused_textarea_caret_visible();
        self.report_sizes();
        self.resolve_highlights();
        self.highlight_dirty = false;
        self.layouts += 1;
        self.dirty.layout = false;
        self.dirty.text = false;
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        self.dirty.full = false;
        self.laid_out_size = Some((width, height));
        Ok(())
    }

    /// Taffy's layout of the tree from `root` in a `width` × `height` window.
    fn compute_from_root(&mut self, root: NodeId, width: f32, height: f32) -> Result<(), String> {
        let text = &mut self.text;
        let nodes = &self.entries;
        let images = &self.images;
        let videos = &self.video_frames;
        let measure_calls = &mut self.measure_calls;
        self.layout
            .compute_layout_with_measure(
                root,
                Size {
                    width: AvailableSpace::Definite(width),
                    height: AvailableSpace::Definite(height),
                },
                |inputs, _, context, style, inline| {
                    *measure_calls += 1;
                    measure_leaf(text, nodes, images, videos, inputs, context, style, inline)
                },
            )
            .map_err(|e| e.to_string())
    }

    /// Marks the way from every changed entry up to the root (`subtree_dirty`), so a build
    /// goes only into subtrees holding a change.
    fn mark_dirty_paths(&mut self) {
        self.mark_dirty_paths_into(None);
    }

    /// `mark_dirty_paths`, giving back the changes a layout takes now, in `dirty_entries`'
    /// order: the entries still changed, but the texts left for after the frame
    /// (`deferred_texts`).
    fn mark_dirty_paths_pending(&mut self) -> Vec<NodeKey> {
        let mut pending = Vec::new();
        self.mark_dirty_paths_into(Some(&mut pending));
        pending
    }

    fn mark_dirty_paths_into(&mut self, mut pending: Option<&mut Vec<NodeKey>>) {
        for &key in &self.dirty_entries {
            let Some(entry) = self.entries.get_mut(key) else {
                continue;
            };
            if let Some(pending) = pending.as_deref_mut()
                && (entry.layout_dirty
                    || entry.structure_dirty
                    || entry.measure_dirty
                    || entry.layout_id.is_none())
                && !self.deferred_texts.contains(&key)
            {
                pending.push(key);
            }
            entry.subtree_dirty = true;
            let mut current = entry.parent;
            while let Some(node) = current {
                let Some(entry) = self.entries.get_mut(node) else {
                    break;
                };
                if entry.subtree_dirty {
                    break;
                }
                entry.subtree_dirty = true;
                current = entry.parent;
            }
        }
    }

    /// The root's handle.
    pub(crate) fn root_key(&self) -> NodeKey {
        self.entries
            .key(&self.root)
            .expect("the root is in the tree")
    }

    /// The handle of the node with this id; for none in the tree, the handle no node has (no
    /// state is kept under it).
    pub(crate) fn key_of(&self, id: &str) -> NodeKey {
        self.entries.key(id).unwrap_or_default()
    }

    /// Drops the handles whose change is in the layout tree now, or that are gone.
    fn prune_dirty_entries(&mut self) {
        let entries = &self.entries;
        self.dirty_entries.retain(|key| {
            entries.get(key).is_some_and(|entry| {
                entry.layout_dirty
                    || entry.structure_dirty
                    || entry.measure_dirty
                    || entry.layout_id.is_none()
            })
        });
        // A mount's worth of room is not kept for the small updates that follow.
        if self.dirty_entries.is_empty() && self.dirty_entries.capacity() > 1024 {
            self.dirty_entries = HashSet::default();
        }
    }

    /// The unrounded window position `positions` laid the children of `id` out from: where it
    /// sits, moved by its `rtl_scroll_shift` (the viewport origin for none).
    fn children_origin(&self, id: Option<NodeKey>) -> Result<(f64, f64), String> {
        let Some(id) = id else {
            return Ok((f64::from(self.viewport.0), f64::from(self.viewport.1)));
        };
        let parent = self.children_origin(self.entries[id].parent)?;
        let origin = self.layout_origin(id, parent)?;
        Ok((origin.0 + rtl_scroll_shift(&self.entries[id]), origin.1))
    }
    /// How far right the right-to-left scroll areas above `entry` placed it (`rtl_scroll_shift`).
    /// Its box less that is where it sits before scrolling for a page that reads the areas'
    /// offsets as CSS `scrollLeft` (0 at the start edge, negative leftwards). Direction is
    /// written into every descendant, so a left-to-right box has none above it.
    fn rtl_shift_above(&self, entry: &Entry) -> f64 {
        if !entry.node.rtl() {
            return 0.0;
        }
        let mut shift = 0.0;
        let mut parent = entry.parent;
        while let Some(key) = parent {
            let above = &self.entries[key];
            shift += rtl_scroll_shift(above);
            parent = above.parent;
        }
        shift
    }
    /// The boxes of these nodes as of the last layout, shaped like their `size`
    /// events: the content box and where the border box sits in the window.
    pub fn layout_boxes(
        &self,
        ids: &[String],
    ) -> std::collections::BTreeMap<String, crate::event::LayoutBox> {
        let round = |value: f64| (value * 100.0).round() / 100.0;
        let mut boxes = std::collections::BTreeMap::new();
        for id in ids {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            let pad = entry.node.insets(StyleKey::Padding);
            let border = entry.node.insets(StyleKey::BorderWidth);
            let width =
                (entry.rect.width() - f64::from(pad[1] + pad[3] + border[1] + border[3])).max(0.0);
            let height =
                (entry.rect.height() - f64::from(pad[0] + pad[2] + border[0] + border[2])).max(0.0);
            // A scroll area's offsets and reach (DOM scrollLeft, scrollTop, scrollHeight), after any scrollTo.
            let scroll =
                entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0 || entry.node.kind == "scroll";
            boxes.insert(
                id.clone(),
                crate::event::LayoutBox {
                    border_height: round(entry.rect.height()),
                    border_width: round(entry.rect.width()),
                    detail: None,
                    height: round(height),
                    scroll_max_x: scroll.then(|| round(entry.scroll_max_x)),
                    scroll_max_y: scroll.then(|| round(entry.scroll_max)),
                    scroll_x: scroll.then(|| round(entry.scroll_x - rtl_scroll_shift(entry))),
                    scroll_y: scroll.then(|| round(entry.scroll)),
                    width: round(width),
                    x: round(entry.rect.x0 - self.rtl_shift_above(entry)),
                    y: round(entry.rect.y0),
                },
            );
        }
        boxes
    }
    /// `layout_boxes` with what devtools draw over a node (`detail`): its margin, border and
    /// padding as laid out, and a grid container's track edges and in-flow items' areas from
    /// the top-left corner of its border box. Taffy keeps no tracks, so the grid lays out once
    /// more, with the way down to it, recording them; the boxes come out as they were.
    pub fn layout_details(
        &mut self,
        ids: &[String],
    ) -> std::collections::BTreeMap<String, crate::event::LayoutBox> {
        let round = |value: f32| (f64::from(value) * 100.0).round() / 100.0;
        let sides = |rect: taffy::geometry::Rect<f32>| crate::event::Insets {
            bottom: round(rect.bottom),
            left: round(rect.left),
            right: round(rect.right),
            top: round(rect.top),
        };
        let mut boxes = self.layout_boxes(ids);
        for id in ids {
            let Some(layout_id) = self.entries.get(id).and_then(|entry| entry.layout_id) else {
                continue;
            };
            let Ok(layout) = self.layout.layout(layout_id) else {
                continue;
            };
            let mut detail = crate::event::LayoutDetail {
                border: sides(layout.border),
                grid: None,
                margin: sides(layout.margin),
                padding: sides(layout.padding),
            };
            let grid = self
                .layout
                .style(layout_id)
                .is_ok_and(|style| style.display == Display::Grid);
            detail.grid = grid.then(|| self.grid_tracks(layout_id)).flatten();
            if let Some(layout_box) = boxes.get_mut(id) {
                layout_box.detail = Some(detail);
            }
        }
        boxes
    }
    /// The grid `layout_id`'s tracks and items' areas (`layout_details`), from a layout of the
    /// root with it marked dirty: the same inputs as the last layout, so the same boxes.
    fn grid_tracks(&mut self, layout_id: NodeId) -> Option<crate::event::GridTracks> {
        let (width, height) = self.laid_out_size?;
        let root = self.entries.get(self.root_key())?.layout_id?;
        self.layout.request_grid_tracks(Some(layout_id));
        let computed = self
            .layout
            .mark_dirty(layout_id)
            .map_err(|e| e.to_string())
            .and_then(|()| self.compute_from_root(root, width, height));
        let tracks = self.layout.take_grid_tracks();
        self.layout.request_grid_tracks(None);
        computed.ok()?;
        let tracks = tracks?;
        let round = |value: f32| (f64::from(value) * 100.0).round() / 100.0;
        let edges = |lines: &[taffy::geometry::Line<f32>]| {
            lines
                .iter()
                .map(|line| [round(line.start), round(line.end)])
                .collect::<Vec<_>>()
        };
        let items = tracks
            .items
            .iter()
            .filter_map(|(node, area)| {
                let key = *self.layout.get_node_context(*node)?;
                let entry = self.entries.get(key)?;
                Some(crate::event::GridItem {
                    height: round(area.bottom - area.top),
                    id: entry.node.id.to_string(),
                    width: round(area.right - area.left),
                    x: round(area.left),
                    y: round(area.top),
                })
            })
            .collect();
        Some(crate::event::GridTracks {
            columns: edges(&tracks.columns),
            items,
            rows: edges(&tracks.rows),
        })
    }
    /// `size` events for nodes that asked for their size, like a ResizeObserver
    /// on the content box: sent on first layout and whenever it changes.
    fn report_sizes(&mut self) {
        let mut seen: HashSet<String> = HashSet::default();
        for id in &self.index.report_sizes {
            let Some(entry) = self.entries.get(id).filter(|entry| entry.node.report_size) else {
                continue;
            };
            seen.insert(id.clone());
            let pad = entry.node.insets(StyleKey::Padding);
            let border = entry.node.insets(StyleKey::BorderWidth);
            let width =
                (entry.rect.width() - f64::from(pad[1] + pad[3] + border[1] + border[3])).max(0.0);
            let height =
                (entry.rect.height() - f64::from(pad[0] + pad[2] + border[0] + border[2])).max(0.0);
            let round = |value: f64| (value * 100.0).round() / 100.0;
            // The content box (ResizeObserver) and where the border box sits in the window.
            let size = (
                round(width),
                round(height),
                round(entry.rect.x0 - self.rtl_shift_above(entry)),
                round(entry.rect.y0),
            );
            if self.reported_sizes.get(id) == Some(&size) {
                continue;
            }
            self.reported_sizes.insert(id.clone(), size);
            self.pending_layout_events.push(
                Frequent::Size {
                    id: id.clone(),
                    width: size.0,
                    height: size.1,
                    x: size.2,
                    y: size.3,
                    border_width: round(entry.rect.width()),
                    border_height: round(entry.rect.height()),
                }
                .into(),
            );
        }
        self.reported_sizes.retain(|id, _| seen.contains(id));
    }

    fn build_layout(
        &mut self,
        id: NodeKey,
        viewport: Option<(f32, f32)>,
    ) -> Result<NodeId, String> {
        let entry = &mut self.entries[id];
        // Nothing in it changed since the last build (`mark_dirty_paths`): the layout tree
        // already holds it as it is. Every change reaches the layout tree, inside deferred
        // subtrees too: what measures them (their parent's intrinsic sizes) reads it.
        if !entry.subtree_dirty
            && viewport.is_none()
            && let Some(layout_id) = entry.layout_id
        {
            return Ok(layout_id);
        }
        entry.subtree_dirty = false;
        let built_before = entry.layout_id.is_some();
        // Lent out while the subtree builds: nothing there reads an ancestor's children.
        let child_ids = std::mem::take(&mut entry.children);
        let children = child_ids
            .iter()
            .map(|&child| {
                if built_before
                    && let Some(created) = self.created_subtrees.as_mut()
                    && self.entries[child].layout_id.is_none()
                {
                    created.push(child);
                }
                self.build_layout(child, None)
            })
            .collect::<Result<Vec<_>, _>>();
        let entry = &mut self.entries[id];
        entry.children = child_ids;
        let children = children?;
        let suppress_root_chrome = self.window_chrome_suppressed && entry.node.id == self.root;
        let fullscreen = self.window_fullscreen;
        let moved = (entry.layout_dirty && entry.inset_only && viewport.is_none())
            .then_some(entry.layout_id)
            .flatten()
            .and_then(|layout_id| self.layout.style(layout_id).ok())
            .map(|current| {
                let mut style = current.clone();
                style.inset = css_layout::layout_inset(entry);
                std::rc::Rc::new(style)
            });
        let style = if moved.is_some() {
            moved
        } else if entry.layout_dirty || entry.layout_id.is_none() || viewport.is_some() {
            // A node's layout style follows from its style, kind and scroll orientation alone
            // unless it animates, is the viewport or is a title bar: such nodes share one.
            let shareable = viewport.is_none()
                && !suppress_root_chrome
                && !entry.animates()
                && entry.node.kind != "titlebar";
            Some(if shareable {
                shared_layout_style(&mut self.layout_styles, entry)
            } else {
                let mut style = layout_style(entry, suppress_root_chrome);
                if fullscreen && entry.node.kind == "titlebar" {
                    style.display = Display::None;
                }
                if let Some((w, h)) = viewport {
                    style.size = Size {
                        width: length(w),
                        height: length(h),
                    };
                }
                std::rc::Rc::new(style)
            })
        } else {
            None
        };
        let layout_id = if let Some(layout_id) = entry.layout_id {
            if let Some(style) = style {
                self.layout
                    .set_style_shared(layout_id, style)
                    .map_err(|e| e.to_string())?;
            }
            if entry.measure_dirty {
                self.layout
                    .mark_dirty(layout_id)
                    .map_err(|e| e.to_string())?;
            }
            layout_id
        } else {
            self.layout_nodes_created += 1;
            let layout_id = self
                .layout
                .new_leaf_with_context(Style::default(), id)
                .map_err(|e| e.to_string())?;
            self.layout
                .set_style_shared(layout_id, style.unwrap())
                .map_err(|e| e.to_string())?;
            layout_id
        };
        if entry.structure_dirty || entry.layout_id.is_none() {
            self.layout
                .set_children(layout_id, &children)
                .map_err(|e| e.to_string())?;
            // A text's children are controls in its lines (HTML phrasing content): each sits at
            // the U+FFFC of its turn in the text (`TextEngine::measure_inline`).
            self.layout.set_inline_content(
                layout_id,
                entry.node.kind == NodeKind::Text && !children.is_empty(),
            );
        }
        entry.layout_id = Some(layout_id);
        entry.layout_dirty = false;
        entry.inset_only = false;
        entry.structure_dirty = false;
        entry.measure_dirty = false;
        Ok(layout_id)
    }
    fn positions(&mut self, id: NodeKey, parent: (f64, f64)) -> Result<BoxRect, String> {
        // Bounds change here, also outside a layout (a deferred subtree finishing).
        self.child_ranges.get_mut().clear();
        let origin = self.layout_origin(id, parent)?;
        let entry = &mut self.entries[id];
        let layout = self
            .layout
            .layout(entry.layout_id.unwrap())
            .map_err(|e| e.to_string())?;
        // `followTail`: a scroll area at its end (or new) stays there as its content grows.
        let follow = entry.node.follow_tail
            && ((entry.node.kind == "scroll" && entry.node.extra().virtual_list.is_none())
                || entry.node.kind == "textarea");
        let horizontal = entry.node.scroll_orientation == ScrollOrientation::Horizontal;
        let (mut before_x, before_y) = (entry.scroll_x, entry.scroll);
        let (was_rect, was_bounds, was_max_x) = (entry.rect, entry.bounds, entry.scroll_max_x);
        let at_end = follow
            && if horizontal {
                entry.scroll_x >= entry.scroll_max_x - 0.5
            } else {
                entry.scroll >= entry.scroll_max - 0.5
            };
        entry.rect = BoxRect::from_origin_size(
            (origin.0.round(), origin.1.round()),
            (layout.size.width as f64, layout.size.height as f64),
        );
        // A box laid out before (a new one is all zero) that moved or changed size.
        if entry.flags.bits & NodeFlags::LAYOUT != 0
            && entry.rect != was_rect
            && (was_rect != BoxRect::ZERO || was_bounds != BoxRect::ZERO)
        {
            self.layout_moves.push((id, was_rect));
        }
        entry.scroll_max_x = if entry.node.kind == NodeKind::Scroll
            && matches!(
                entry.node.scroll_orientation,
                ScrollOrientation::Horizontal | ScrollOrientation::Both
            ) {
            layout.scroll_width() as f64
        } else if entry.node.kind == NodeKind::Code {
            let pad = entry.node.insets(StyleKey::Padding);
            let border = entry.node.insets(StyleKey::BorderWidth);
            let viewport =
                (entry.rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0);
            (self.text.measure(id, None).0 as f64
                + f64::from(self.text.code_gutter_inset(&entry.node))
                - viewport)
                .max(0.0)
        } else if entry.node.kind == NodeKind::Textarea {
            let (low, high, width) = if crate::text::field_nowrap(&entry.node) {
                let (width, _) = textarea_viewport(&entry.node, entry.rect);
                let (low, high) = textarea_line_extent(&mut self.text, id, width);
                (low, high, f64::from(width))
            } else {
                (0.0, 0.0, 0.0)
            };
            // An origin the text moved is no scroll.
            before_x += entry.input_scroll_x() - low;
            entry.set_scroll_origin_x(low);
            (high - low - width).max(0.0)
        } else {
            0.0
        };
        entry.scroll_max = if entry.node.kind == NodeKind::Scroll
            && matches!(
                entry.node.scroll_orientation,
                ScrollOrientation::Vertical | ScrollOrientation::Both
            ) {
            layout.scroll_height() as f64
        } else if entry.node.kind == NodeKind::Textarea {
            let (width, height) = textarea_viewport(&entry.node, entry.rect);
            (self.text.measure(id, Some(width)).1 as f64 - height).max(0.0)
        } else {
            0.0
        };
        // A right-to-left scroll area starts at its right end and keeps its offset from there
        // as its content grows or shrinks, as a browser's does (`rtl_scroll_shift`).
        if entry.node.kind == NodeKind::Scroll && entry.node.rtl() {
            let grown = entry.scroll_max_x - was_max_x;
            entry.scroll_x += grown;
            before_x += grown;
        }
        if at_end && horizontal {
            entry.scroll_x = entry.scroll_max_x;
        } else if at_end {
            entry.scroll = entry.scroll_max;
        }
        entry.scroll_x = entry.scroll_x.clamp(0.0, entry.scroll_max_x);
        entry.scroll = entry.scroll.clamp(0.0, entry.scroll_max);
        let moved =
            (entry.scroll_x - before_x).abs() > 1e-6 || (entry.scroll - before_y).abs() > 1e-6;
        self.hover_after_scroll |= moved;
        if follow && moved {
            let scroll_left = entry.scroll_x - rtl_scroll_shift(entry);
            let (offset, max) = if horizontal {
                (scroll_left, entry.scroll_max_x)
            } else {
                (entry.scroll, entry.scroll_max)
            };
            self.pending_layout_events.push(
                Frequent::Scroll {
                    id: entry.node.id.clone(),
                    offset,
                    max,
                    offset_x: scroll_left,
                    offset_y: entry.scroll,
                    max_x: entry.scroll_max_x,
                    max_y: entry.scroll_max,
                    source: "layout",
                }
                .into(),
            );
            self.dirty.full_paint = true;
        }
        let (reach, clips) = paint_reach(&entry.node, entry.rect);
        let mut bounds = entry.rect.inset(reach);
        if entry.children.is_empty() {
            entry.bounds = bounds;
            return Ok(bounds);
        }
        // Its subtree was left as it was: what it holds is taken to move with it.
        if entry.layout_deferred {
            if !clips {
                bounds = bounds.union(was_bounds + (entry.rect.origin() - was_rect.origin()));
            }
            entry.bounds = bounds;
            return Ok(bounds);
        }
        let children_origin = (origin.0 + rtl_scroll_shift(entry), origin.1);
        // Lent out while the children are placed, as `build_layout` does.
        let children = std::mem::take(&mut entry.children);
        let mut placed = Ok(());
        for &child in &children {
            match self.positions(child, children_origin) {
                Ok(child_bounds) if !clips => bounds = bounds.union(child_bounds),
                Ok(_) => {}
                Err(error) => {
                    placed = Err(error);
                    break;
                }
            }
        }
        let entry = &mut self.entries[id];
        entry.children = children;
        placed?;
        entry.bounds = bounds;
        Ok(bounds)
    }
    fn resolve_highlights(&mut self) {
        self.highlight_ranges.clear();
        // No search highlight anywhere (nearly every frame of nearly every app): nothing to match.
        // (With counts reported before, the full pass below reports them gone.)
        if self.highlight_counts.is_empty() && self.index.highlights.is_empty() {
            self.highlight_focus.clear();
            self.highlight_match_cache.clear();
            return;
        }
        let mut counts = HashMap::default();
        let mut queries = HashMap::default();
        let mut focus = HashMap::default();
        let mut focus_requests = Vec::new();
        let mut groups: HashMap<String, Vec<String>> = HashMap::default();
        for id in self.order() {
            let entry = &self.entries[id];
            if entry.rect.width() <= 0.0
                || entry.rect.height() <= 0.0
                || self.is_inert(*id)
                || self.is_virtual_parked(self.entries.id(*id))
                || !matches!(
                    entry.node.kind.as_str(),
                    "text" | "markdown" | "code" | "diff"
                )
            {
                continue;
            }
            let mut ancestor = Some(*id);
            while let Some(candidate) = ancestor {
                let parent = &self.entries[candidate];
                if parent.node.extra().highlight.is_some() {
                    groups
                        .entry(parent.node.id.clone())
                        .or_default()
                        .push(entry.node.id.clone());
                    break;
                }
                ancestor = parent.parent;
            }
        }
        for (owner_id, leaves) in groups {
            let Some(highlight) = self.entries[&owner_id].node.extra().highlight.as_ref() else {
                continue;
            };
            let mut content = String::new();
            let mut segments = Vec::<(String, Range<usize>)>::new();
            let mut previous: Option<&str> = None;
            for id in &leaves {
                let entry = &self.entries[id];
                if entry.node.text.is_empty() {
                    continue;
                }
                if let Some(previous_id) = previous {
                    let before = &self.entries[previous_id];
                    let adjacent = before.parent == entry.parent
                        && (before.rect.y0 - entry.rect.y0).abs() <= 2.0
                        && (before.rect.x1 - entry.rect.x0).abs() <= 2.0
                        && !before.node.text.ends_with('\n')
                        && !entry.node.text.starts_with('\n');
                    if !adjacent {
                        content.push('\n');
                    }
                }
                let start = content.len();
                content.push_str(&entry.node.text);
                segments.push((id.clone(), start..content.len()));
                previous = Some(id);
            }
            if content.is_empty() {
                continue;
            }
            let cached = self.highlight_match_cache.get(&owner_id).filter(|cached| {
                cached.content == content
                    && cached.query == highlight.query
                    && cached.ranges == highlight.ranges
                    && cached.case_sensitive == highlight.case_sensitive
                    && cached.whole_word == highlight.whole_word
            });
            let matches: Vec<Range<usize>> = if let Some(cached) = cached {
                cached.matches.clone()
            } else {
                #[cfg(test)]
                {
                    self.highlight_searches += 1;
                }
                let matches: Vec<Range<usize>> =
                    if !highlight.query.is_empty() && highlight.query.len() <= 4096 {
                        find_literal(&content, &highlight.query, highlight.case_sensitive)
                            .into_iter()
                            .filter(|found| {
                                !highlight.whole_word
                                    || (content[..found.start]
                                        .chars()
                                        .next_back()
                                        .is_none_or(|ch| !is_search_word_char(ch))
                                        && content[found.end..]
                                            .chars()
                                            .next()
                                            .is_none_or(|ch| !is_search_word_char(ch)))
                            })
                            .take(50_000)
                            .collect()
                    } else {
                        explicit_highlight_ranges(&content, &highlight.ranges)
                    };
                self.highlight_match_cache.insert(
                    owner_id.clone(),
                    HighlightMatchCache {
                        content,
                        query: highlight.query.clone(),
                        ranges: highlight.ranges.clone(),
                        case_sensitive: highlight.case_sensitive,
                        whole_word: highlight.whole_word,
                        matches: matches.clone(),
                    },
                );
                matches
            };
            counts.insert(owner_id.clone(), matches.len());
            queries.insert(
                owner_id.clone(),
                (
                    highlight.query.clone(),
                    highlight.case_sensitive,
                    highlight.whole_word,
                ),
            );
            if let Some(index) = highlight.active_index
                && let Some(found) = matches.get(index)
                && let Some((id, segment)) = segments
                    .iter()
                    .find(|(_, segment)| segment.start < found.end && found.start < segment.end)
            {
                let start = found.start.max(segment.start) - segment.start;
                let end = found.end.min(segment.end) - segment.start;
                let signature = (highlight.query.clone(), index, id.clone(), start);
                if self.highlight_focus.get(&owner_id) != Some(&signature) {
                    focus_requests.push((id.clone(), start..end));
                }
                focus.insert(owner_id.clone(), signature);
            }
            for (index, found) in matches.into_iter().enumerate() {
                let wash = if highlight.active_index == Some(index) {
                    highlight.active_color.as_deref().unwrap_or("#ffbd2e")
                } else {
                    highlight.color.as_deref().unwrap_or("#fff2a8")
                };
                let first = segments.partition_point(|(_, segment)| segment.end <= found.start);
                for (id, segment) in segments.iter().skip(first) {
                    if segment.start >= found.end {
                        break;
                    }
                    let start = found.start.max(segment.start);
                    let end = found.end.min(segment.end);
                    if start < end {
                        self.highlight_ranges.entry(id.clone()).or_default().push(
                            TextPaintHighlight {
                                range: start - segment.start..end - segment.start,
                                color: color(wash),
                            },
                        );
                    }
                }
            }
        }
        for (id, count) in &counts {
            if self.highlight_counts.get(id) != Some(count)
                || self.highlight_count_queries.get(id) != queries.get(id)
            {
                let (query, case_sensitive, whole_word) = &queries[id];
                self.pending_layout_events.push(Event::Highlight(Highlight {
                    case_sensitive: *case_sensitive,
                    id: id.clone(),
                    match_count: *count,
                    query: query.clone(),
                    whole_word: *whole_word,
                }));
            }
        }
        for id in self.highlight_counts.keys() {
            if !counts.contains_key(id) && self.entries.contains_key(id) {
                let (query, case_sensitive, whole_word) = &self.highlight_count_queries[id];
                self.pending_layout_events.push(Event::Highlight(Highlight {
                    case_sensitive: *case_sensitive,
                    id: id.clone(),
                    match_count: 0,
                    query: query.clone(),
                    whole_word: *whole_word,
                }));
            }
        }
        for ranges in self.highlight_ranges.values_mut() {
            ranges.sort_by_key(|highlight| highlight.range.start);
        }
        self.highlight_counts = counts;
        self.highlight_match_cache
            .retain(|id, _| self.highlight_counts.contains_key(id));
        self.highlight_count_queries = queries;
        self.highlight_focus = focus;
        for (id, range) in focus_requests {
            self.scroll_highlight_into_view(&id, range);
        }
    }

    fn scroll_highlight_into_view(&mut self, id: &str, range: Range<usize>) {
        if let Err(message) = self.finish_deferred_holding(id) {
            self.warnings.push(message);
        }
        let Some(entry) = self.entries.get(id) else {
            return;
        };
        let node = entry.node.clone();
        let rect = entry.rect;
        let pad = node.insets(StyleKey::Padding);
        let border = node.insets(StyleKey::BorderWidth);
        let (left, top, right, bottom) = if node.kind == "diff" {
            let Some(RichContent::Diff { rows, .. }) = node.rich.as_deref() else {
                return;
            };
            let Some(row) = rows
                .iter()
                .position(|row| row.range.start < range.end && range.start < row.range.end)
            else {
                return;
            };
            let line_height = node.line_height_px(node.font_size(13.0), 1.5).max(1.0) as f64;
            (
                0.0,
                row as f64 * line_height,
                rect.width(),
                (row + 1) as f64 * line_height,
            )
        } else {
            let width =
                (rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
            if node.kind == "markdown" {
                self.text
                    .reveal_markdown_range(self.key_of(id), range.start, range.end, width);
            }
            let wrap = (node.kind != "code").then_some(width);
            let Some(wash) = self
                .text
                .range_rects(self.key_of(id), range.start, range.end, wrap)
                .into_iter()
                .next()
            else {
                return;
            };
            (wash.x0, wash.y0, wash.x1, wash.y1)
        };
        let offset = self.ancestor_scroll_offset(id);
        let gutter = if node.kind == "code" {
            f64::from(self.text.code_gutter_inset(&node))
        } else {
            0.0
        };
        let mut target = BoxRect::new(
            rect.x0 + pad[3] as f64 + border[3] as f64 + gutter + left - offset.x,
            rect.y0 + pad[0] as f64 + border[0] as f64 + top - offset.y,
            rect.x0 + pad[3] as f64 + border[3] as f64 + gutter + right - offset.x,
            rect.y0 + pad[0] as f64 + border[0] as f64 + bottom - offset.y,
        );
        if node.kind == "code" && self.entries[id].scroll_max_x > 0.0 {
            let viewport = self.visible_rect(id).unwrap();
            let current = self.entries[id].scroll_x;
            target = target + Vec2::new(-current, 0.0);
            let desired = current
                + reveal_delta(
                    target.x0,
                    target.x1,
                    viewport.x0 + gutter,
                    viewport.x1,
                    12.0,
                );
            let events = self.scroll_to_2d(id, desired, self.entries[id].scroll);
            target = target + Vec2::new(current - self.entries[id].scroll_x, 0.0);
            self.pending_layout_events.extend(events);
        }
        let mut parent = self.entries[id].parent;
        while let Some(parent_key) = parent {
            let entry = &self.entries[parent_key];
            let next = entry.parent;
            if entry.node.kind == "scroll" {
                let parent_id = entry.node.id.clone();
                let viewport = self.visible_rect(&parent_id).unwrap();
                let old_x = entry.scroll_x;
                let old_y = entry.scroll;
                let dx = if entry.scroll_max_x > 0.0 {
                    reveal_delta(target.x0, target.x1, viewport.x0, viewport.x1, 12.0)
                } else {
                    0.0
                };
                let dy = if entry.scroll_max > 0.0 {
                    reveal_delta(target.y0, target.y1, viewport.y0, viewport.y1, 12.0)
                } else {
                    0.0
                };
                let events = self.scroll_to_2d(&parent_id, old_x + dx, old_y + dy);
                let updated = &self.entries[&parent_id];
                target = target + Vec2::new(old_x - updated.scroll_x, old_y - updated.scroll);
                self.pending_layout_events.extend(events);
            }
            parent = next;
        }
    }
    /// Records that `id` paints differently (`paint_changed`).
    fn mark_paint_changed(&mut self, id: impl EntryKey) {
        let Some(key) = id.key_in(&self.entries) else {
            return;
        };
        if self.paint_changed_most || self.paint_changed.contains(&key) {
            return;
        }
        if (self.paint_changed.len() + 1) * 2 >= self.entries.len() {
            self.paint_changed_most = true;
            self.paint_changed.clear();
            return;
        }
        self.paint_changed.insert(key);
    }

    pub(crate) fn paint<P: PaintTarget>(&mut self, scale: f64, target: &mut P) {
        // Without image nodes the plan that dropped the last one left nothing wanted; skipping
        // it keeps a first frame from faulting in the pages of the image code.
        if !self.image_ids.is_empty() {
            self.plan_images(scale);
        }
        self.images_painted_missing.clear();
        if self.highlight_dirty {
            self.resolve_highlights();
            self.highlight_dirty = false;
        }
        if !self.svgs.is_empty() || !self.svg_images.is_empty() {
            self.svg_frame += 1;
        }
        self.painted_nodes = 0;
        self.video_painted.clear();
        self.surface_painted.clear();
        self.composed_spins_now.clear();
        self.spins_shown_now.clear();
        (self.paint_has_links, self.paint_has_decorations) = (
            !self.index.links.is_empty(),
            !self.index.decorations.is_empty(),
        );
        if !self.index.sticky.is_empty() || !self.sticky_painted.is_empty() {
            self.mark_sticky_moved();
        }
        // A colour `currentcolor` gives changes only with what paints differently.
        if !self.index.current_colored.is_empty()
            && (self.dirty.full_paint || self.paint_changed_most || !self.paint_changed.is_empty())
        {
            self.resolve_current_colours();
        }
        self.paint_moves = target.moves_spans();
        if !self.paint_moves {
            for key in std::mem::take(&mut self.paint_moved) {
                self.mark_paint_changed(key);
            }
            // Painted elsewhere, the last Vello frame's record is of no use any more.
            self.scene_cache = Default::default();
        }
        // Search highlights span several texts: one text's change can move another's.
        // When most of the tree changed, finding what holds a change costs more than it saves.
        self.paint_reuse = !self.dirty.full_paint
            && self.highlight_ranges.is_empty()
            && !self.paint_changed_most
            && self.paint_changed.len() * 2 < self.entries.len();
        self.paint_holds_changed.clear();
        self.paint_changed_depth = 0;
        if self.paint_reuse {
            for &key in &self.paint_changed {
                let mut current = Some(key);
                while let Some(key) = current {
                    if !self.paint_holds_changed.insert(key) {
                        break;
                    }
                    current = self.entries.get(key).and_then(|entry| entry.parent);
                }
            }
            // A moved subtree is reused, moved: what holds it paints again.
            for &key in &self.paint_moved_parents {
                let mut current = self.entries.contains_key(key).then_some(key);
                while let Some(key) = current {
                    if !self.paint_holds_changed.insert(key) {
                        break;
                    }
                    current = self.entries[key].parent;
                }
            }
        }
        let target = &mut crate::paint::TransformTarget::new(target);
        let root_rect = self.entries[&self.root].rect;
        self.paint_hidden = false;
        self.paint_node(&self.root.clone(), Vec2::ZERO, scale, root_rect, target);
        self.paint_status_bar_strip(scale, target);
        // In the order hit testing uses (`refresh_stacking`). From the first layer shown past
        // the window on, each is drawn in a popup window (`beyond_root`).
        let mut beyond = false;
        for portal in self.portal_order.clone() {
            let offset = self.ancestor_scroll_offset(&portal);
            // It paints apart from what holds it but reads it (`currentColor`, a link's colour,
            // `textDecoration`): a change there is a change above it.
            let changed_above = self.paint_reuse
                && std::iter::successors(self.entries[&portal].parent, |&key| {
                    self.entries[key].parent
                })
                .any(|key| self.paint_changed.contains(&key));
            self.paint_changed_depth += usize::from(changed_above);
            let clip = self.portal_clip(&portal, root_rect);
            beyond = beyond || (self.overlay_area.is_some() && self.past_root(&portal));
            if beyond {
                let region: Vec<_> = self
                    .beyond_root_region(&portal)
                    .into_iter()
                    .map(|rect| rect.scale_from_origin(scale))
                    .collect();
                target.begin_beyond_root(&portal, &region);
            }
            // It inherits `visibility` from the boxes holding it, painted apart from it.
            self.paint_hidden = self.entries[&portal]
                .parent
                .is_some_and(|parent| self.hidden(parent));
            if !self.held_transparent(&portal) {
                self.paint_node(&portal, offset, scale, clip, target);
            }
            self.paint_hidden = false;
            if beyond {
                target.end_beyond_root();
            }
            self.paint_changed_depth -= usize::from(changed_above);
        }
        if self.touch_select.is_some() {
            self.paint_touch_select(scale, target);
        }
        if self.edit_menu.is_some() {
            self.paint_edit_menu(scale, target);
        }
        if self.popup_menu.is_some() {
            self.paint_popup_menu(scale, target);
        }
        self.paint_frame_overlay(scale, root_rect, target);
        self.composed_spins = std::mem::take(&mut self.composed_spins_now);
        self.spins_shown = std::mem::take(&mut self.spins_shown_now);
        self.keep_shown_animations();
        #[cfg(target_os = "windows")]
        self.evict_icon_frames();
        if !self.spin_images.is_empty() {
            let composed = &self.composed_spins;
            self.spin_images.retain(|id, _| composed.contains(id));
        }
        self.paints += 1;
        self.paint_has_links = true;
        self.paint_has_decorations = true;
        self.dirty.paint = false;
        self.dirty.full_paint = false;
        self.paint_changed.clear();
        self.paint_changed_most = false;
        self.paint_holds_changed.clear();
        self.paint_moved.clear();
        self.paint_moved_parents.clear();
        if !self.filter_images.is_empty() {
            let entries = &self.entries;
            self.filter_images.retain(|id, _| entries.contains_key(id));
        }
        if !self.remote_painted.is_empty() || !self.remote_last.is_empty() {
            self.want_painted_remote_images();
        }
    }
    /// Whether a box holding the portal layer `id` is held at opacity 0, which paints nothing of
    /// what it holds: nor the layer, painted apart from it. One whose opacity is moving (fading
    /// out, or in from 0 on its first frame) still shows it whole.
    fn held_transparent(&self, id: &str) -> bool {
        let mut current = self.entries[id].parent;
        while let Some(key) = current {
            let entry = &self.entries[key];
            let state = self.visual_state_for(&entry.node.id, &entry.node);
            if visual_motion(entry, StyleKey::Opacity, state).is_none()
                && visual_number(&entry.node, StyleKey::Opacity, 1.0, state) <= 0.0
            {
                return true;
            }
            current = entry.parent;
        }
        false
    }
    /// The solid background of a TitleBar laid out at the top of the viewport, if there is one:
    /// on Android the app's top bar, which the status bar above it takes the colour of.
    pub(crate) fn top_bar_background(&self) -> Option<std::borrow::Cow<'_, str>> {
        if self.viewport.1 <= 0.0 || self.index.titlebars.is_empty() {
            return None;
        }
        let top = f64::from(self.viewport.1);
        self.index
            .titlebars
            .iter()
            .filter_map(|id| self.entries.get(id))
            .filter(|entry| entry.node.kind == "titlebar" && (entry.rect.y0 - top).abs() < 0.5)
            .find_map(|entry| hex_background(&entry.node))
    }
    /// The laid-out box of a TitleBar's maximize button (`windowAction: "toggleMaximize"`) in
    /// window coordinates: Windows answers the hit test there as for the system's maximize
    /// button, which shows Windows 11's snap layouts.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn maximize_button_rect(&self) -> Option<BoxRect> {
        self.index.maximize_buttons.iter().find_map(|id| {
            let in_titlebar =
                std::iter::successors(self.entries.key(id), |key| self.entries[*key].parent)
                    .any(|key| self.entries[key].node.kind == "titlebar");
            in_titlebar
                .then(|| self.visible_rect(id))
                .flatten()
                .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
        })
    }
    /// The strip above the viewport (Android's status bar) in the top bar's colour, so the bar
    /// runs up under the system's icons instead of stopping at a band of window background.
    fn paint_status_bar_strip<P: PaintTarget>(&self, scale: f64, target: &mut P) {
        let Some(background) = self.top_bar_background() else {
            return;
        };
        let right = f64::from(self.viewport.0 + self.viewport.2);
        // One logical pixel under the bar (which paints over it): the bar's top edge lands
        // between device pixels and would otherwise antialias into a light seam.
        target.fill(
            Fill::NonZero,
            Affine::scale(scale),
            color(&background),
            &BoxRect::new(0.0, 0.0, right, f64::from(self.viewport.1) + 1.0),
        );
    }
    /// Toggles the frame-time overlay. Returns true when a repaint is needed.
    pub fn set_frame_overlay(&mut self, enabled: bool) -> bool {
        if enabled == self.frame_overlay.is_some() {
            return false;
        }
        self.frame_overlay = enabled.then(VecDeque::new);
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        true
    }
    /// Records a presented frame's CPU time. Never schedules a frame itself:
    /// the graph refreshes only when something else repaints, so an idle
    /// window stays at zero frames.
    pub fn record_frame_time(&mut self, milliseconds: f64) {
        let Some(samples) = &mut self.frame_overlay else {
            return;
        };
        if !milliseconds.is_finite() || milliseconds < 0.0 {
            return;
        }
        if samples.len() == FRAME_OVERLAY_SAMPLES {
            samples.pop_front();
        }
        samples.push_back(milliseconds as f32);
    }
    #[cfg(test)]
    pub fn frame_samples(&self) -> Option<Vec<f32>> {
        self.frame_overlay
            .as_ref()
            .map(|samples| samples.iter().copied().collect())
    }
    fn paint_frame_overlay<P: PaintTarget>(&self, scale: f64, root: BoxRect, target: &mut P) {
        let Some(samples) = &self.frame_overlay else {
            return;
        };
        const WIDTH: f64 = 180.0;
        const HEIGHT: f64 = 48.0;
        let x0 = (root.x1 - WIDTH - 8.0).max(root.x0);
        let y1 = root.y1 - 8.0;
        let y0 = (y1 - HEIGHT).max(root.y0);
        let transform = Affine::scale(scale);
        target.fill(
            Fill::NonZero,
            transform,
            Color::from_rgba8(15, 23, 42, 210),
            &RoundedRect::new(x0, y0, x0 + WIDTH, y1, 4.0),
        );
        let height = y1 - y0;
        let bar = WIDTH / FRAME_OVERLAY_SAMPLES as f64;
        let start = x0 + WIDTH - bar * samples.len() as f64;
        for (index, &sample) in samples.iter().enumerate() {
            let ms = f64::from(sample);
            let ratio = (ms / FRAME_OVERLAY_CEILING_MS).clamp(0.02, 1.0);
            let colour = if ms <= FRAME_OVERLAY_BUDGET_MS {
                Color::from_rgba8(74, 222, 128, 255)
            } else if ms <= FRAME_OVERLAY_CEILING_MS {
                Color::from_rgba8(250, 204, 21, 255)
            } else {
                Color::from_rgba8(248, 113, 113, 255)
            };
            let x = start + bar * index as f64;
            target.fill(
                Fill::NonZero,
                transform,
                colour,
                &BoxRect::new(x, y1 - height * ratio, x + bar, y1),
            );
        }
        let budget_y = y1 - height * (FRAME_OVERLAY_BUDGET_MS / FRAME_OVERLAY_CEILING_MS);
        target.fill(
            Fill::NonZero,
            transform,
            Color::from_rgba8(255, 255, 255, 140),
            &BoxRect::new(x0, budget_y, x0 + WIDTH, budget_y + 1.0),
        );
    }
    pub(crate) fn visual_state_for(&self, id: &str, node: &Node) -> VisualState {
        // Nothing focused, hovered or pressed (an animation the pointer is not over): every
        // node is in its plain state, without the lookups below for each of thousands.
        if self.focused.is_none()
            && self.hovered.is_none()
            && self.pressed.is_none()
            && self.active_linger.is_none()
            && self.hover_styled.is_empty()
            && self.group_hovered.is_empty()
        {
            return VisualState {
                disabled: node.disabled || self.in_dimmed(node.key),
                inactive: !self.window_focused,
                ..VisualState::default()
            };
        }
        let otp_slot_focused = node.extra().control.as_ref().is_some_and(|control| {
            if control.role != "otpSlot" || control.group.is_empty() {
                return false;
            }
            let Some(focused) = self.focused.as_deref() else {
                return false;
            };
            if focused != control.group {
                return false;
            }
            let Some(input) = self.entries.get(focused) else {
                return false;
            };
            let value = input.node.extra().value.as_deref().unwrap_or("");
            // A selected character (a clicked filled slot) marks its own slot.
            let position = match self.selection_anchor {
                Some(anchor) if anchor != self.caret => anchor.min(self.caret),
                _ => self.caret,
            };
            let caret = floor_boundary(value, position.min(value.len()));
            let caret_slot = value[..caret].graphemes(true).count();
            let max_slot = control.max.max(0.0) as usize;
            control.value.max(0.0) as usize == caret_slot.min(max_slot)
        });
        let delegate_focused = self.delegate_focused(id);
        let focus_within = node.style.at(StyleKey::FocusWithin).is_object()
            && self
                .focused
                .as_deref()
                .is_some_and(|focused| focused == id || self.is_descendant_of(focused, id));
        VisualState {
            group_hovered: self.group_hovered.iter().any(|hovered| hovered == id),
            group_active: self.group_active_for(id, node),
            focus_within,
            hovered: self.hovered.as_deref() == Some(id)
                || self.hover_styled.iter().any(|hovered| hovered == id),
            active: (self.pressed.as_deref() == Some(id) && self.hovered.as_deref() == Some(id))
                || self.active_linger.as_deref() == Some(id),
            focused: self.focused.as_deref() == Some(id) || otp_slot_focused || delegate_focused,
            focus_visible: (self.focused.as_deref() == Some(id)
                || otp_slot_focused
                || delegate_focused)
                && self.focus_visible,
            disabled: node.disabled || self.in_dimmed(node.key),
            inactive: !self.window_focused,
        }
    }

    /// A selection's colour in `node` (`selection_color`), with the root's inactive colour.
    fn selection_paint(&self, node: &Node, state: VisualState) -> Color {
        selection_color(
            node,
            state,
            self.entries.get(&self.root).map(|entry| &*entry.node),
        )
    }

    /// The window became or stopped being the active one: what `inactive` styles and shows a
    /// selection repaints, without a layout.
    pub fn set_window_focused(&mut self, focused: bool) {
        if self.window_focused == focused {
            return;
        }
        self.window_focused = focused;
        let styled: Vec<String> = self.index.inactive_styled.iter().cloned().collect();
        // A `transition` animates the change, as any state change (`sync_state_transitions`).
        self.state_candidates.extend(styled.iter().cloned());
        let selection_shown = self.static_selection.is_some()
            || (self.focused.is_some() && self.selection_anchor.is_some_and(|a| a != self.caret))
            || self.ime.is_some();
        if selection_shown {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        } else if !styled.is_empty() {
            self.invalidate_hover_paint(&[], &styled);
        }
    }

    /// A window focus change made by a script (headless, `debug` input) rather than the OS:
    /// what the runtime does with the tree on `Focused`, and the events the app then gets.
    pub fn script_window_focus(&mut self, focused: bool) -> Vec<Event> {
        if self.window_focused == focused {
            return vec![];
        }
        let mut events = vec![Event::WindowFocus(WindowFocus::new(focused))];
        if !focused {
            events.extend(self.outside_dismissal_on_deactivate());
            events.extend(self.cancel_pointer_drag());
            if let Some(blurred) = self.blur() {
                events.push(Event::Blur(Target::new(blurred)));
            }
        }
        self.set_window_focused(focused);
        events
    }

    fn text_decoration_for(&self, id: &str) -> String {
        // No decoration anywhere (looked up once per paint): no ancestor walk per text.
        if !self.paint_has_decorations {
            return "none".into();
        }
        let mut current = Some(id);
        while let Some(current_id) = current {
            let Some(entry) = self.entries.get(current_id) else {
                break;
            };
            // Most boxes set no decoration in any state: skip working out their state.
            if !style_sets_anywhere(&entry.node, StyleKey::TextDecoration) {
                current = self.entries.parent_of(entry);
                continue;
            }
            let state = self.visual_state_for(current_id, &entry.node);
            if let Some(value) = visual_value(&entry.node, StyleKey::TextDecoration, state).as_str()
            {
                return value.to_string();
            }
            current = self.entries.parent_of(entry);
        }
        "none".into()
    }

    /// How the box whose `text-decoration` applies draws it: its `text-decoration-style`, and
    /// its `text-decoration-color`, `-thickness` and `text-underline-offset` in its state.
    fn text_decoration_paint_for(&self, id: &str) -> DecorationPaint {
        let mut current = Some(id);
        while let Some(current_id) = current {
            let Some(entry) = self.entries.get(current_id) else {
                break;
            };
            if !style_sets_anywhere(&entry.node, StyleKey::TextDecoration) {
                current = self.entries.parent_of(entry);
                continue;
            }
            let state = self.visual_state_for(current_id, &entry.node);
            let node = &entry.node;
            if visual_value(node, StyleKey::TextDecoration, state).is_string() {
                return DecorationPaint {
                    style: node
                        .style
                        .at(StyleKey::TextDecorationStyle)
                        .as_str()
                        .map_or_else(Default::default, crate::text::DecorationStyle::parse),
                    color: string_color(visual_value(node, StyleKey::TextDecorationColor, state)),
                    thickness: visual_value(node, StyleKey::TextDecorationThickness, state)
                        .as_f64()
                        .filter(|thickness| thickness.is_finite() && *thickness >= 0.0),
                    offset: visual_value(node, StyleKey::TextUnderlineOffset, state)
                        .as_f64()
                        .filter(|offset| offset.is_finite()),
                };
            }
            current = self.entries.parent_of(entry);
        }
        DecorationPaint::default()
    }

    fn link_foreground_for(&self, id: &str) -> Option<Color> {
        // No link anywhere (looked up once per paint): no ancestor walk per text.
        if !self.paint_has_links {
            return None;
        }
        let mut current = self.entries.parent_of(self.entries.get(id)?);
        while let Some(current_id) = current {
            let entry = self.entries.get(current_id)?;
            if entry
                .node
                .extra()
                .control
                .as_ref()
                .is_some_and(|control| control.role == "link")
            {
                let state = self.visual_state_for(current_id, &entry.node);
                return Some(visual_color(
                    &entry.node,
                    StyleKey::Foreground,
                    "#18181b",
                    state,
                ));
            }
            current = self.entries.parent_of(entry);
        }
        None
    }

    pub(crate) fn resolved_text_foreground(&self, id: &str, fallback: &str) -> Color {
        if let Some(link_foreground) = self.link_foreground_for(id) {
            return link_foreground;
        }
        let entry = &self.entries[id];
        let state = self.visual_state_for(id, &entry.node);
        self.current_foreground(id, own_foreground(&entry.node, fallback, state))
    }
    /// `paint_node_content` for a node `simple_paint` accepts: its solid background and its
    /// text, in the same commands the full paint records, without the lookups for everything
    /// such a node cannot have. False, having painted nothing, when the text needs more
    /// (it overflows its box, a decoration, a selection): the full paint then runs.
    fn paint_simple<P: PaintTarget>(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
        target: &mut P,
    ) -> bool {
        self.ensure_text(id);
        let entry = &self.entries[id];
        // Parsed into the kept node (a clone's cache would be lost with it).
        let simple = entry.node.simple_style();
        let node = entry.node.clone();
        let rect = entry.rect + Vec2::new(-offset.x, -offset.y);
        let transform = Affine::scale(scale);
        let text_paint = if node.kind == "text" {
            let pad = simple.padding;
            let available_width = (rect.width() - pad[1] as f64 - pad[3] as f64).max(0.0) as f32;
            let (width, height) = self.text.measure(self.key_of(id), Some(available_width));
            // As the full paint decides: only a text that fits its box draws unclipped.
            if f64::from(width) > rect.width() + 0.5 || f64::from(height) > rect.height() + 0.5 {
                return false;
            }
            if self.static_selection_range_for(id).is_some()
                || self.text_decoration_for(id) != "none"
            {
                return false;
            }
            let (x, y) = (rect.x0 + pad[3] as f64, rect.y0 + pad[0] as f64);
            let ink = f64::from(simple.font_size);
            let visible_y = (
                clip.y0.max(rect.y0 - ink) - y,
                clip.y1.min(rect.y1 + ink) - y,
            );
            let foreground = if self.paint_has_links {
                self.resolved_text_foreground(id, "#18181b")
            } else {
                let state = self.visual_state_for(id, &node);
                self.current_foreground(id, own_foreground(&node, "#18181b", state))
            };
            Some((x, y, available_width, visible_y, foreground))
        } else {
            None
        };
        let entry = &self.entries[id];
        let radii = simple.radii.map(f64::from);
        let shape = RoundedRect::from_rect(rect, (radii[0], radii[1], radii[2], radii[3]));
        let scrolled = Vec2::new(entry.scroll_x, entry.scroll) + self.overscroll_of(id);
        let children = self.paint_children(id, offset + scrolled, clip, false);
        self.painted_nodes += 1;
        let background = colour_from(&background_vector(node.style.at(StyleKey::Background)));
        if background.components[3] > 0.0 {
            target.fill(Fill::NonZero, transform, background, &shape);
        }
        if let Some((x, y, width, visible_y, foreground)) = text_paint {
            self.text.draw(
                target,
                &node,
                crate::text::TextDrawArea {
                    origin: (x, y),
                    width,
                    visible_y,
                    scroll_x: 0.0,
                    editing: false,
                },
                foreground,
                scale,
            );
        }
        for (child, offset) in &children {
            self.paint_node(child, *offset, scale, clip, target);
        }
        true
    }

    /// Paints `id`'s children, inside its padding box when it clips its overflow and moved by
    /// its scroll (`scrolled`); they inherit its `visibility` (`hidden`).
    fn paint_box_children<P: PaintTarget>(
        &mut self,
        (id, node): (&str, &Node),
        (rect, border, radii): (BoxRect, [f64; 4], [f64; 4]),
        scrolled: Vec2,
        (offset, scale, clip): (Vec2, f64, BoxRect),
        hidden: bool,
        target: &mut P,
    ) {
        let transform = Affine::scale(scale);
        let clips_children = clips_overflow(node);
        // CSS clips overflow to the padding box: inside the border, each corner's radius
        // shrunk by its borders. Clipping to the border box let a child (a poster scaled on
        // hover) paint over the border, where an overlay filling the padding box left it bare.
        let padding_box = BoxRect::new(
            rect.x0 + border[3],
            rect.y0 + border[0],
            (rect.x1 - border[1]).max(rect.x0 + border[3]),
            (rect.y1 - border[2]).max(rect.y0 + border[0]),
        );
        let inner_radii = inner_corner_radii(radii, border);
        // A square box holding all its ancestors' clip lets through needs no layer of its own.
        let clip_layer = clips_children
            && !(inner_radii == (0.0, 0.0, 0.0, 0.0) && padding_box.union(clip) == padding_box);
        if clip_layer {
            target.push_clip(
                Fill::NonZero,
                transform,
                &RoundedRect::from_rect(padding_box, inner_radii),
            );
        }
        let child_clip = if clips_children {
            clip.intersect(padding_box)
        } else {
            clip
        };
        // Retained scrolling (CPU renderer): the content paints unscrolled and the target
        // moves it by the scroll, snapped to whole device pixels as browsers scroll, so a
        // frame that only scrolls moves the pixels already drawn. A rounded clip would move
        // its corners with them: those boxes paint scrolled geometry.
        let device_scroll = Vec2::new((scrolled.x * scale).round(), (scrolled.y * scale).round());
        let retained_scroll = node.kind == "scroll"
            && clips_children
            && inner_radii == (0.0, 0.0, 0.0, 0.0)
            && target.scroll_begin(
                scroll_paint_key(id),
                BoxRect::new(
                    child_clip.x0 * scale,
                    child_clip.y0 * scale,
                    child_clip.x1 * scale,
                    child_clip.y1 * scale,
                ),
                device_scroll,
            );
        let (child_offset, child_clip) = if retained_scroll {
            (offset, child_clip + device_scroll / scale)
        } else {
            (offset + scrolled, child_clip)
        };
        self.paint_retained_scroll += usize::from(retained_scroll);
        let inherited = std::mem::replace(&mut self.paint_hidden, hidden);
        for (child, offset) in &self.paint_children(id, child_offset, child_clip, node.portal) {
            self.paint_node(child, *offset, scale, child_clip, target);
        }
        self.paint_hidden = inherited;
        self.paint_retained_scroll -= usize::from(retained_scroll);
        if retained_scroll {
            target.scroll_end();
        }
        if clip_layer {
            target.pop_layer();
        }
    }

    /// The children of `id` to paint at `offset` inside `clip`, in paint order (by stacking
    /// level, ties in document order), each with its own offset (a sticky one's moved by its
    /// `sticky_shift`): portals only when `portals`, and none `paint_node` would paint nothing
    /// of. A long list in layout order costs a binary search (`children_in_y`), any other a
    /// bounds test per row, not a paint call.
    fn paint_children(
        &self,
        id: &str,
        offset: Vec2,
        clip: BoxRect,
        portals: bool,
    ) -> Vec<(String, Vec2)> {
        let entry = &self.entries[id];
        self.ordered_children(
            entry.node.key,
            &entry.children,
            Some((clip.y0 + offset.y, clip.y1 + offset.y)),
        )
        .iter()
        .map(|&child| (&self.entries[child], offset - self.sticky_shift(child)))
        .filter(|(child, offset)| {
            (portals || !child.node.portal)
                && !self.paint_culled(&child.node.id, child, *offset, clip)
        })
        .map(|(child, offset)| (child.node.id.clone(), offset))
        .collect()
    }

    /// The children of `id` whose bounds may reach from `min` to `max` (vertically, in its
    /// content's coordinates): a binary search when a long list's bounds lie top to bottom in
    /// order and none of its children paints or takes the pointer past them (a filter, a
    /// transform, a state one too, or a running motion), with no layout pending; every child
    /// otherwise. Each one left out is one `paint_culled` culls and no hit test reaches.
    /// Whether a list lies so is kept per parent (`child_ranges`).
    fn children_in_y<'a>(
        &self,
        id: NodeKey,
        children: &'a [NodeKey],
        min: f64,
        max: f64,
    ) -> &'a [NodeKey] {
        #[cfg(test)]
        if self.child_ranges_off {
            return children;
        }
        if children.len() < 128
            || self.dirty.text
            || self.dirty.layout
            || self.stacked_parents.contains(&id)
            || (!self.layout_hosts.is_empty() && self.layout_hosts.contains(&id))
            // Motions start and end without a patch: looked up each time (there are few).
            || self.animating.iter().any(|child| {
                self.entries
                    .get(child)
                    .is_some_and(|entry| entry.parent == Some(id))
            })
        {
            return children;
        }
        let ordered = *self.child_ranges.borrow_mut().entry(id).or_insert_with(|| {
            let mut previous = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            children.iter().all(|key| {
                let entry = &self.entries[*key];
                let next = (entry.bounds.y0, entry.bounds.y1);
                let in_order = next.0 >= previous.0 && next.1 >= previous.1;
                previous = next;
                in_order
                    && entry.flags.bits & NodeFlags::TRANSFORM == 0
                    && !style_sets_anywhere(&entry.node, StyleKey::Filter)
            })
        });
        if !ordered {
            return children;
        }
        #[cfg(test)]
        self.child_ranges_used.set(self.child_ranges_used.get() + 1);
        let start = children.partition_point(|key| self.entries[*key].bounds.y1 < min);
        let visible = &children[start..];
        let end = visible.partition_point(|key| self.entries[*key].bounds.y0 <= max);
        &visible[..end]
    }

    /// Whether a node and its subtree lie wholly outside `clip` and nothing can bring them in:
    /// no transform (it maps the clip), filter (its shadow reaches past the bounds) or motion.
    fn paint_culled(&self, id: &str, entry: &Entry, offset: Vec2, clip: BoxRect) -> bool {
        let bounds = entry.bounds + Vec2::new(-offset.x, -offset.y);
        (bounds.x1 <= clip.x0
            || bounds.x0 >= clip.x1
            || bounds.y1 <= clip.y0
            || bounds.y0 >= clip.y1)
            && !entry.animates()
            && (self.layout_hosts.is_empty() || !self.layout_hosts.contains(&entry.node.key))
            && !style_sets_anywhere(&entry.node, StyleKey::Filter)
            && ((self.animating.is_empty() && self.transformed.is_empty())
                || self.node_transform(id, offset).is_none())
    }
    /// Paints one node and its subtree, applying its `transform` (translate /
    /// scale about the box centre) to everything underneath. Layout, hit
    /// testing and hover use the untransformed box.
    fn paint_node<P: PaintTarget>(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
        target: &mut P,
    ) {
        // Retained painting: a plain subtree records what it paints under a key of where, how
        // and how large it paints, and the next frame adds that again when nothing in it, above
        // it or around it changed (`paint_changed`, `dirty.full_paint`).
        if !self.spinning.is_empty()
            && self.spin_compositing.as_deref() != Some(id)
            && self.spinning.contains(id)
        {
            // Visited every frame the target records, whatever repaints: a reused parent would
            // drop its compositor layer, or leave it out of `spins_shown` and stop its turning.
            target.cache_taint();
            if target.composes_spin() && self.compose_spin(id, offset, scale, clip, target) {
                return;
            }
        }
        let Some(entry) = self.entries.get(id) else {
            return;
        };
        if !paints_retained(entry) {
            target.cache_taint();
            self.paint_node_now(id, offset, scale, clip, target);
            return;
        }
        let key = {
            use std::hash::{Hash, Hasher};
            #[cfg(feature = "fxhash")]
            let mut hasher = rustc_hash::FxHasher::default();
            #[cfg(not(feature = "fxhash"))]
            let mut hasher = std::hash::DefaultHasher::new();
            id.hash(&mut hasher);
            // Inherited from what holds it, which a portal is painted apart from.
            self.paint_hidden.hash(&mut hasher);
            for value in [
                offset.x,
                offset.y,
                scale,
                clip.x0,
                clip.y0,
                clip.x1,
                clip.y1,
                entry.rect.width(),
                entry.rect.height(),
            ] {
                value.to_bits().hash(&mut hasher);
            }
            hasher.finish()
        };
        let origin = vello::kurbo::Point::new(entry.rect.x0 - offset.x, entry.rect.y0 - offset.y);
        // Inside its clip nothing of it is cut: it paints the same wherever it is. (What reads
        // the clip anyway pins it where it is: a transform, a fade, a snapped line.)
        let bounds = entry.bounds + Vec2::new(-offset.x, -offset.y);
        let movable = self.paint_moves
            && clip.x0 <= bounds.x0
            && clip.y0 <= bounds.y0
            && bounds.x1 <= clip.x1
            && bounds.y1 <= clip.y1;
        // Without reuse this frame (most of the tree changed) nothing is looked up.
        let own_changed = self.paint_reuse && self.paint_changed.contains(&entry.node.key);
        let reuse = self.paint_reuse
            && self.paint_changed_depth == 0
            && !self.paint_holds_changed.contains(&entry.node.key);
        if target.cache_begin_at(key, reuse, origin, movable) {
            return;
        }
        if own_changed {
            self.paint_changed_depth += 1;
        }
        self.paint_node_now(id, offset, scale, clip, target);
        if own_changed {
            self.paint_changed_depth -= 1;
        }
        target.cache_end();
    }

    fn paint_node_now<P: PaintTarget>(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
        target: &mut P,
    ) {
        let Some(local) = self.node_transform(id, offset) else {
            self.paint_clipped(id, offset, scale, clip, target);
            return;
        };
        // Culling and visible text ranges run in the node's own space: where the clip falls in
        // it depends on where the node is, so what it paints is not to be moved elsewhere.
        target.cache_pin();
        let local_clip = local.inverse().transform_rect_bbox(clip);
        let device = Affine::scale(scale) * local * Affine::scale(1.0 / scale);
        target.push_transform(device);
        self.paint_clipped(id, offset, scale, local_clip, target);
        target.pop_transform();
    }

    /// CSS `clip-path: path([nonzero | evenodd,] "<svg path>")` in the box's
    /// coordinates: clips the node and its subtree when painting.
    fn paint_clipped<P: PaintTarget>(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
        target: &mut P,
    ) {
        let Some(entry) = self.entries.get(id) else {
            return;
        };
        let clip_path = entry
            .node
            .style
            .at(StyleKey::ClipPath)
            .as_str()
            .and_then(parse_css_clip_path)
            .map(|path| (entry.rect, path));
        let filtered = self.filtering.as_deref() != Some(id) && self.current_filter(id).is_some();
        if filtered
            && let Some(filter) = self.offscreen_filter(id, offset, scale, clip)
            && self.paint_filtered(id, offset, scale, clip, target, &filter)
        {
            return;
        }
        let colors = if filtered {
            self.per_draw_colors(id)
        } else {
            Vec::new()
        };
        let recolored = !colors.is_empty() && target.push_color_filter(&colors);
        if let Some((rect, (fill, path))) = clip_path {
            let origin = rect + Vec2::new(-offset.x, -offset.y);
            target.push_clip(
                fill,
                Affine::scale(scale) * Affine::translate((origin.x0, origin.y0)),
                &path,
            );
            self.paint_node_content(id, offset, scale, clip, target);
            target.pop_layer();
        } else {
            self.paint_node_content(id, offset, scale, clip, target);
        }
        if recolored {
            target.pop_color_filter();
        }
    }

    /// The `filter` `id` paints with now: its own or its state's (`hover`, `focus`, …).
    fn current_filter(&self, id: &str) -> Option<View<'_>> {
        let entry = self.entries.get(id)?;
        if !style_sets_anywhere(&entry.node, StyleKey::Filter) {
            return None;
        }
        let state = self.visual_state_for(id, &entry.node);
        Some(visual_value(&entry.node, StyleKey::Filter, state)).filter(|filter| !filter.is_null())
    }

    /// A `filter` the box paint cannot draw itself, in device pixels. A childless box whose
    /// paint the filter's steps leave as a layer would (`draws_like_a_layer`) blurs as it paints
    /// and takes its colour functions per draw (`paint_clipped`); anything else (children,
    /// which may overlap, a drop shadow, text, images, gradients, or several draws a colour
    /// function clamps) is painted offscreen.
    fn offscreen_filter(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
    ) -> Option<crate::paint::FilterSpec> {
        use crate::paint::FilterStep;
        let entry = self.entries.get(id)?;
        let childless = entry.children.is_empty();
        // CSS `drop-shadow()` without a colour casts `currentColor`.
        let current = || {
            let state = self.visual_state_for(id, &entry.node);
            self.current_foreground(id, own_foreground(&entry.node, "currentColor", state))
        };
        let steps = filter_steps(self.current_filter(id)?, scale, current);
        if steps.is_empty() {
            return None;
        }
        let shadow = steps
            .iter()
            .any(|step| matches!(step, FilterStep::DropShadow { .. }));
        if !shadow && childless && self.draws_like_a_layer(id, offset, scale, clip, &steps) {
            return None;
        }
        Some(crate::paint::FilterSpec { steps })
    }

    /// Whether childless `id` painted per draw through `steps` (its colours through their
    /// matrices, its background blurred as it paints) shows what painting it into a layer and
    /// filtering that does. Draws of one colour each keep their coverage and alpha either way,
    /// and an affine colour map keeps how they mix, so the colour functions agree unless they
    /// clamp a colour of overlapping draws. A blur is not compared: the background blurs per
    /// draw, as before colour functions existed, which is not exactly the layer's blur.
    fn draws_like_a_layer(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
        steps: &[crate::paint::FilterStep],
    ) -> bool {
        use crate::paint::FilterStep;
        let mut probe = crate::paint::ColorDrawProbe::default();
        // Painted as the layer paints it: unfiltered.
        let previous = self.filtering.replace(id.to_string());
        self.paint_node_content(id, offset, scale, clip, &mut probe);
        self.filtering = previous;
        if probe.other {
            return false;
        }
        if steps.iter().any(|step| matches!(step, FilterStep::Blur(_))) {
            return probe.colors.len() == 1 && probe.plain_box;
        }
        let matrices: Vec<_> = steps
            .iter()
            .filter_map(|step| match step {
                FilterStep::Matrix(matrix) => Some(matrix),
                _ => None,
            })
            .collect();
        probe.colors.len() <= 1
            || probe.colors.iter().all(|colour| {
                let mut rgb = [
                    colour.components[0],
                    colour.components[1],
                    colour.components[2],
                ];
                matrices.iter().all(|matrix| {
                    rgb = std::array::from_fn(|row| {
                        let weights = matrix[row];
                        weights[0] * rgb[0]
                            + weights[1] * rgb[1]
                            + weights[2] * rgb[2]
                            + weights[3] * colour.components[3]
                            + weights[4]
                    });
                    rgb.iter().all(|value| (-1e-4..=1.0 + 1e-4).contains(value))
                })
            })
    }

    /// The colour functions of `id`'s `filter` a box takes per draw (none when it paints
    /// offscreen, `offscreen_filter`, or inside that pass).
    fn per_draw_colors(&self, id: &str) -> Vec<crate::paint::ColorMatrix> {
        let Some(filter) = self.current_filter(id) else {
            return Vec::new();
        };
        filter_steps(filter, 1.0, || Color::TRANSPARENT)
            .into_iter()
            .filter_map(|step| match step {
                crate::paint::FilterStep::Matrix(matrix) => Some(matrix),
                _ => None,
            })
            .collect()
    }

    /// Paints the subtree of `id` unfiltered on the CPU through `filter` and draws the
    /// result as an image (kept while its pixels stay the same). False when the area is
    /// too large: it is then painted unfiltered.
    #[allow(clippy::too_many_arguments)]
    fn paint_filtered<P: PaintTarget>(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
        target: &mut P,
        filter: &crate::paint::FilterSpec,
    ) -> bool {
        let entry = &self.entries[id];
        // A `layout` node shrinking paints past its laid-out box, its shadows with it.
        let painted = Self::painted_rect(entry);
        let bounds = BoxRect::new(
            entry.bounds.x0,
            entry.bounds.y0,
            entry.bounds.x1 + (painted.x1 - entry.rect.x1).max(0.0),
            entry.bounds.y1 + (painted.y1 - entry.rect.y1).max(0.0),
        ) + Vec2::new(-offset.x, -offset.y);
        let reach = filter.reach() / scale;
        let area = bounds
            .inflate(reach, reach)
            .intersect(clip.inflate(reach, reach));
        let device = BoxRect::new(
            (area.x0 * scale).floor(),
            (area.y0 * scale).floor(),
            (area.x1 * scale).ceil(),
            (area.y1 * scale).ceil(),
        );
        let (width, height) = (device.width(), device.height());
        if !(width >= 1.0 && height >= 1.0 && width <= 4096.0 && height <= 4096.0) {
            return false;
        }
        let origin = Vec2::new(device.x0 / scale, device.y0 / scale);
        let previous = self.filtering.replace(id.to_string());
        let inner_clip = (clip + Vec2::new(-origin.x, -origin.y)).inflate(reach, reach);
        // What the subtree paints, hashed without drawing: unchanged, the last image stands.
        let hash = {
            let mut hasher = crate::paint::PaintHasher::new();
            {
                let mut mapped = crate::paint::TransformTarget::new(&mut hasher);
                self.paint_clipped(id, offset + origin, scale, inner_clip, &mut mapped);
            }
            use std::hash::{Hash, Hasher};
            let mut all = std::collections::hash_map::DefaultHasher::new();
            (
                hasher.finish(),
                width as u32,
                height as u32,
                format!("{filter:?}"),
            )
                .hash(&mut all);
            all.finish()
        };
        let cached = self
            .filter_images
            .get(id)
            .filter(|(last, _)| *last == hash)
            .map(|(_, image)| image.clone());
        let image = match cached {
            Some(image) => image,
            None => {
                let pixels =
                    crate::paint::rasterize_filtered(width as u16, height as u16, filter, |cpu| {
                        let mut mapped = crate::paint::TransformTarget::new(cpu);
                        self.paint_clipped(id, offset + origin, scale, inner_clip, &mut mapped);
                    });
                let image = ImageData {
                    data: Blob::new(Arc::new(pixels)),
                    format: ImageFormat::Rgba8,
                    alpha_type: ImageAlphaType::AlphaPremultiplied,
                    width: width as u32,
                    height: height as u32,
                };
                self.filter_images
                    .insert(id.to_string(), (hash, image.clone()));
                image
            }
        };
        self.filtering = previous;
        target.draw_image(
            &format!("filter:{id}"),
            &image,
            Affine::translate((device.x0, device.y0)),
        );
        true
    }

    /// Hands spinner `id` to the system compositor (`PaintTarget::spin_layer`): its subtree
    /// painted once, unturned, on the CPU, then turned by the compositor at the display's
    /// rate. Only a plain turn about the box's centre qualifies (no other transform, motion or
    /// filter), with nothing painted after it over where it turns. False, painting nothing,
    /// otherwise: the subtree paints turned in the frame.
    fn compose_spin<P: PaintTarget>(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
        target: &mut P,
    ) -> bool {
        let Some(entry) = self.entries.get(id) else {
            return false;
        };
        let node = &entry.node;
        let Some(period) = spin_period(node) else {
            return false;
        };
        // A mask over it fades it in the frame; a layer above the frame would not be.
        let masked = std::iter::successors(Some(id), |current| {
            self.entries.parent_of(self.entries.get(*current)?)
        })
        .any(|current| {
            self.entries
                .get(current)
                .is_some_and(|entry| !entry.node.style.at(StyleKey::MaskImage).is_null())
        });
        if masked
            || entry.animates()
            || node.string(StyleKey::Display, "flex") == "none"
            || style_sets_anywhere(node, StyleKey::Transform)
            || node.style.contains(StyleKey::TransformMatrix)
            || style_sets_anywhere(node, StyleKey::Filter)
        {
            return false;
        }
        let shown = Vec2::new(-offset.x, -offset.y);
        let (rect, bounds) = (entry.rect + shown, entry.bounds + shown);
        let pivot = rect.center();
        // Turning, the subtree sweeps the circle through its farthest corner.
        let reach = [
            (bounds.x0, bounds.y0),
            (bounds.x1, bounds.y0),
            (bounds.x0, bounds.y1),
            (bounds.x1, bounds.y1),
        ]
        .iter()
        .map(|&(x, y)| (x - pivot.x).hypot(y - pivot.y))
        .fold(0.0, f64::max);
        let swept = BoxRect::new(
            pivot.x - reach,
            pivot.y - reach,
            pivot.x + reach,
            pivot.y + reach,
        );
        if swept.intersect(clip).is_zero_area() || self.painted_over(id, swept) {
            return false;
        }
        let device = BoxRect::new(
            (bounds.x0 * scale).floor(),
            (bounds.y0 * scale).floor(),
            (bounds.x1 * scale).ceil(),
            (bounds.y1 * scale).ceil(),
        );
        let (width, height) = (device.width(), device.height());
        if !(width >= 1.0 && height >= 1.0 && width <= 1024.0 && height <= 1024.0) {
            return false;
        }
        let origin = Vec2::new(device.x0 / scale, device.y0 / scale);
        let local = BoxRect::new(0.0, 0.0, width / scale, height / scale);
        let previous = self.spin_compositing.replace(id.to_string());
        let key = {
            let mut hasher = crate::paint::PaintHasher::new();
            {
                let mut mapped = crate::paint::TransformTarget::new(&mut hasher);
                self.paint_clipped(id, offset + origin, scale, local, &mut mapped);
            }
            hasher.finish() ^ ((width as u64) << 32 | height as u64)
        };
        let image = match self.spin_images.get(id).filter(|(last, _)| *last == key) {
            Some((_, image)) => image.clone(),
            None => {
                let pixels = crate::paint::rasterize_filtered(
                    width as u16,
                    height as u16,
                    &Default::default(),
                    |cpu| {
                        let mut mapped = crate::paint::TransformTarget::new(cpu);
                        self.paint_clipped(id, offset + origin, scale, local, &mut mapped);
                    },
                );
                let image = ImageData {
                    data: Blob::new(Arc::new(pixels)),
                    format: ImageFormat::Rgba8,
                    alpha_type: ImageAlphaType::AlphaPremultiplied,
                    width: width as u32,
                    height: height as u32,
                };
                self.spin_images
                    .insert(id.to_string(), (key, image.clone()));
                image
            }
        };
        self.spin_compositing = previous;
        let layer = crate::paint::SpinLayer {
            image: &image,
            key,
            origin: vello::kurbo::Point::new(device.x0, device.y0),
            pivot: vello::kurbo::Point::new(pivot.x * scale, pivot.y * scale),
            period_ms: period,
            angle: std::f64::consts::TAU * (self.motion_time_ms.rem_euclid(period) / period),
        };
        let taken = target.spin_layer(id, &layer);
        if !taken {
            return false;
        }
        self.painted_nodes += 1;
        self.composed_spins_now.insert(id.to_string());
        self.spins_shown_now.insert(id.to_string());
        true
    }

    /// Whether anything painted after `id` (not inside it) may show in `area` (window
    /// coordinates): a compositor layer for `id` would wrongly cover it.
    fn painted_over(&self, id: &str, area: BoxRect) -> bool {
        // Walked in paint order (`paint_node_content`, portals after the root), only into
        // boxes reaching `area`; `id` itself and what precedes it do not count.
        struct Walk<'a> {
            id: &'a str,
            area: BoxRect,
            /// `id`'s ancestors: before `id`, only they lead to what paints after it.
            chain: Vec<&'a str>,
            after: bool,
        }
        fn walk(tree: &Tree, node: &str, offset: Vec2, state: &mut Walk<'_>) -> bool {
            let (id, area) = (state.id, state.area);
            if node == id {
                state.after = true;
                return false;
            }
            if !state.after && !state.chain.contains(&node) {
                return false;
            }
            let Some(entry) = tree.entries.get(node) else {
                return false;
            };
            let after = state.after;
            let shown = Vec2::new(-offset.x, -offset.y);
            let rect = entry.rect + shown;
            let reaches = !(entry.bounds + shown).intersect(area).is_zero_area();
            // Anything after it reaching there may paint there, now or in a state (a hover
            // background, a focus outline): none may.
            if after {
                return reaches;
            }
            // An ancestor paints its scrollbars after what it holds.
            if !after
                && (entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0)
                && matches!(entry.node.kind.as_str(), "scroll" | "textarea")
            {
                let bars = [
                    BoxRect::new(rect.x1 - 16.0, rect.y0, rect.x1, rect.y1),
                    BoxRect::new(rect.x0, rect.y1 - 16.0, rect.x1, rect.y1),
                ];
                if bars.iter().any(|bar| !bar.intersect(area).is_zero_area()) {
                    return true;
                }
            }
            let scrolled = offset + Vec2::new(entry.scroll_x, entry.scroll);
            for child in tree.hit_order(node, &entry.children).iter() {
                if tree.entries[child].node.portal && !entry.node.portal {
                    continue;
                }
                let offset = scrolled - tree.sticky_shift(*child);
                if walk(tree, tree.entries.id(*child), offset, state) {
                    return true;
                }
            }
            false
        }
        // Painted over everything: the frame-time overlay, and the status bar's strip.
        if self.frame_overlay.is_some()
            || (self.viewport.1 > 0.0 && area.y0 < f64::from(self.viewport.1))
        {
            return true;
        }
        let mut chain = Vec::new();
        let mut current = self
            .entries
            .get(id)
            .and_then(|entry| self.entries.parent_of(entry));
        while let Some(ancestor) = current {
            chain.push(ancestor);
            current = self
                .entries
                .get(ancestor)
                .and_then(|entry| self.entries.parent_of(entry));
        }
        let mut state = Walk {
            id,
            area,
            chain,
            after: false,
        };
        if walk(self, &self.root, Vec2::ZERO, &mut state) {
            return true;
        }
        self.portal_order.iter().any(|portal| {
            walk(
                self,
                portal,
                self.ancestor_scroll_offset(portal),
                &mut state,
            )
        })
    }

    /// The node's transform in layout space, if it is not the identity: its own, moved by a
    /// running `layout` track (`animate_layout_moves`) as a FLIP transform is.
    pub(crate) fn node_transform(&self, id: &str, offset: Vec2) -> Option<Affine> {
        self.placed_transform(id, offset, false)
    }

    /// `node_transform` as hit tests take it: a box a press may style as it rests
    /// (`resting_motion`).
    fn hit_transform(&self, id: &str, offset: Vec2) -> Option<Affine> {
        self.placed_transform(id, offset, true)
    }

    fn placed_transform(&self, id: &str, offset: Vec2, at_rest: bool) -> Option<Affine> {
        if self.animating.is_empty() && !self.transformed.contains(id) {
            return None;
        }
        let entry = self.entries.get(id)?;
        let own = self.own_transform(id, entry, offset, at_rest);
        match Self::layout_shift(entry) {
            Some(shift) => Some(Affine::translate(shift) * own.unwrap_or(Affine::IDENTITY)),
            None => own,
        }
    }

    /// `node_transform` without a `layout` track's move; `at_rest` as hit tests take it.
    fn own_transform(
        &self,
        id: &str,
        entry: &Entry,
        offset: Vec2,
        at_rest: bool,
    ) -> Option<Affine> {
        if !self.transformed.contains(id) && entry.motion("transform").is_none() {
            return None;
        }
        let (state, track) = if at_rest {
            self.hit_motion(id, entry, StyleKey::Transform)
        } else {
            let state = self.visual_state_for(id, &entry.node);
            (state, visual_motion(entry, StyleKey::Transform, state))
        };
        let values = track
            .map(|track| track.current.clone())
            .or_else(|| motion_value(&entry.node, "transform", state))
            .unwrap_or_else(|| transform_vector(View::Null));
        let at =
            |index: usize, fallback: f64| values.get(index).map_or(fallback, |v| f64::from(*v));
        // Percent translations are of the box's own size, as in CSS: as it paints.
        let painted = Self::painted_rect(entry);
        let x = at(0, 0.0) + at(9, 0.0) / 100.0 * painted.width();
        let y = at(1, 0.0) + at(10, 0.0) / 100.0 * painted.height();
        let (scale_x, scale_y) = (at(2, 1.0), at(3, 1.0));
        let (rotate, skew_x, skew_y) = (at(4, 0.0), at(5, 0.0), at(6, 0.0));
        let (origin_x, origin_y) = (at(7, 0.5), at(8, 0.5));
        // Painted for its compositor layer, a spinner is unturned: the compositor turns it.
        let angle = rotate.to_radians()
            + spin_period(&entry.node)
                .filter(|_| self.spin_compositing.as_deref() != Some(id))
                .map_or(0.0, |period| {
                    std::f64::consts::TAU * (self.motion_time_ms.rem_euclid(period) / period)
                });
        // `transformMatrix`: CSS `transform: matrix(a, b, c, d, e, f)` with
        // `transform-origin: 0 0`, applied inside the box's other transforms.
        let matrix = entry
            .node
            .style
            .at(StyleKey::TransformMatrix)
            .as_array()
            .and_then(|values| {
                let values: Vec<f64> = values.filter_map(View::as_f64).collect();
                (values.len() == 6 && values.iter().all(|v| v.is_finite())).then(|| {
                    Affine::new([
                        values[0], values[1], values[2], values[3], values[4], values[5],
                    ])
                })
            });
        if x == 0.0
            && y == 0.0
            && scale_x == 1.0
            && scale_y == 1.0
            && angle == 0.0
            && skew_x == 0.0
            && skew_y == 0.0
            && matrix.is_none()
        {
            return None;
        }
        let rect = painted + Vec2::new(-offset.x, -offset.y);
        // CSS `transform-origin`: the pivot of rotate, scale and skew; the centre by default.
        let centre = vello::kurbo::Point::new(
            rect.x0 + rect.width() * origin_x,
            rect.y0 + rect.height() * origin_y,
        );
        let skew = Affine::new([
            1.0,
            skew_y.to_radians().tan(),
            skew_x.to_radians().tan(),
            1.0,
            0.0,
            0.0,
        ]);
        let base = Affine::translate((centre.x + x, centre.y + y))
            * Affine::rotate(angle)
            * skew
            * Affine::scale_non_uniform(scale_x, scale_y)
            * Affine::translate((-centre.x, -centre.y));
        Some(match matrix {
            Some(matrix) => {
                base * Affine::translate((rect.x0, rect.y0))
                    * matrix
                    * Affine::translate((-rect.x0, -rect.y0))
            }
            None => base,
        })
    }

    fn paint_node_content<P: PaintTarget>(
        &mut self,
        id: &str,
        offset: Vec2,
        scale: f64,
        clip: BoxRect,
        target: &mut P,
    ) {
        let entry = &self.entries[id];
        let bounds = entry.bounds + Vec2::new(-offset.x, -offset.y);
        if bounds.x1 <= clip.x0
            || bounds.x0 >= clip.x1
            || bounds.y1 <= clip.y0
            || bounds.y0 >= clip.y1
        {
            return;
        }
        if !self.spinning.is_empty()
            && self.spinning.contains(id)
            && self.entries[id].node.string(StyleKey::Display, "flex") != "none"
        {
            self.spins_shown_now.insert(id.to_string());
            // Its own paint is never added again either: every frame finds it shown.
            target.cache_taint();
        }
        // On screen: a text dropped while offscreen (`TextEngine::evict`) is shaped again.
        self.ensure_text(id);
        let entry = &self.entries[id];
        if self.simple_paint_enabled
            && entry.node.simple_paint()
            && !entry.animates()
            && self.filtering.is_none()
            && !self.paint_hidden
            && id != self.root
            && self.paint_simple(id, offset, scale, clip, target)
        {
            return;
        }
        let entry = &self.entries[id];
        let node = entry.node.clone();
        if node.string(StyleKey::Display, "flex") == "none" || node.kind.is_scene_entity() {
            return;
        }
        let laid_out = entry.rect + Vec2::new(-offset.x, -offset.y);
        let rect = Self::painted_rect(entry) + Vec2::new(-offset.x, -offset.y);
        let scroll_x = entry.scroll_x;
        let scroll = entry.scroll;
        let scroll_max_x = entry.scroll_max_x;
        let scroll_max = entry.scroll_max;
        let overscroll = self.overscroll_of(id);
        self.painted_nodes += 1;
        let transform = Affine::scale(scale);
        let state = self.visual_state_for(id, &node);
        // Paint-time values of running colour/shadow transitions. A state style
        // with no transition of its own still wins over a JS-driven track.
        let animated: HashMap<String, Vec<f32>> = entry
            .motions()
            .into_iter()
            .flatten()
            .filter(|(key, track)| {
                track.state_driven
                    || !StyleKey::from_name(key)
                        .is_some_and(|key| visual_state_overrides(&node, key, state))
            })
            .map(|(key, track)| (key.clone(), track.current.clone()))
            .collect();
        let suppress_root_chrome = self.window_chrome_suppressed && id == self.root;
        let radii = if suppress_root_chrome {
            [0.0; 4]
        } else {
            visual_corner_radii(entry, state)
        };
        // Shadows, glass and outlines take one radius; the largest corner stands in
        // for them until they go per-corner. The box itself is exact.
        let radius = radii.iter().copied().fold(0.0, f64::max);
        let shape = RoundedRect::from_rect(rect, (radii[0], radii[1], radii[2], radii[3]));
        let border = if suppress_root_chrome {
            [0.0; 4]
        } else {
            node.insets(StyleKey::BorderWidth)
                .map(|value| value.max(0.0) as f64)
        };
        let hidden = self.hidden_in(entry, self.paint_hidden);
        let mut opacity =
            visual_motion_number(entry, StyleKey::Opacity, 1.0, state).clamp(0.0, 1.0);
        // Painted per draw, a filter's `opacity()` is an opacity group: it fades what the box
        // paints together, as `opacity` does (the colour functions leave alpha alone).
        let filter = visual_value(&node, StyleKey::Filter, state);
        if self.filtering.as_deref() != Some(id) && !filter.is_null() {
            for step in filter_steps(filter, 1.0, || Color::TRANSPARENT) {
                if let crate::paint::FilterStep::Matrix(matrix) = step {
                    opacity *= matrix[3][3];
                }
            }
        }
        if opacity <= 0.0001 {
            // An image with `onLoad` loads while transparent too, so it can fade in once loaded.
            if node.kind == "image"
                && node.extra().report_load
                && let Some(key) = image_cache_key(&node)
            {
                self.image_painted(&node, key, rect, target.node_transform() * transform);
            }
            return;
        }
        let opacity_layer = opacity < 0.9999;
        if opacity_layer {
            // The layer only bounds what fades. In unscrolled content the clip moves with every
            // scroll step, which would make an unchanged fade look new: its box (and room for
            // shadows) stays put instead. Bounded by the clip, the fade is not moved elsewhere.
            let shape = if self.paint_retained_scroll > 0 {
                bounds.inflate(256.0, 256.0)
            } else {
                target.cache_pin();
                clip
            };
            target.push_opacity(opacity, transform, &shape);
        }
        // CSS `mask-image`: a gradient whose alpha the box and its content keep.
        let mask = node
            .style
            .field_of(StyleKey::MaskImage)
            .filter(|value| !value.is_null())
            .and_then(|value| paint_gradient(&background_vector(value), rect));
        if let Some(mask) = &mask {
            target.push_mask(transform, rect, mask);
        }
        let scrolled = Vec2::new(scroll_x, scroll) + overscroll;
        // CSS `visibility: hidden`: nothing of the box itself paints (no background, border,
        // text, scrollbar), what it holds does where it is `visible`, faded and masked with it.
        if hidden {
            self.paint_box_children(
                (id, &node),
                (rect, border, radii),
                scrolled,
                (offset, scale, clip),
                true,
                target,
            );
            if let Some(mask) = &mask {
                target.pop_mask(transform, rect, mask);
            }
            if opacity_layer {
                target.pop_layer();
            }
            return;
        }
        let shadows = if suppress_root_chrome {
            Vec::new()
        } else {
            animated.get("boxShadow").map_or_else(
                || box_shadows(&node, state),
                |values| box_shadows_from(values),
            )
        };
        for shadow in shadows.iter().rev().filter(|shadow| !shadow.inset) {
            paint_outer_shadow(target, transform, rect, radius, shape, shadow);
        }
        if node.style.at(StyleKey::WindowBackdrop).is_str("blur") {
            target.window_backdrop(transform, rect, radius);
        }
        let background = animated.get("background").map_or_else(
            || background_vector(visual_value(&node, StyleKey::Background, state)),
            |values| values.to_vec(),
        );
        let glass = if suppress_root_chrome {
            None
        } else {
            let glass = glass_params(visual_value(&node, StyleKey::Glass, state));
            match (glass, animated.get("glass")) {
                (Some(mut glass), Some(lens)) if lens.len() >= 5 => {
                    glass.blur = lens[0].clamp(0.0, 64.0);
                    glass.saturate = lens[1].clamp(0.0, 4.0);
                    glass.refraction = lens[2].clamp(0.0, 48.0);
                    glass.highlight = lens[3].clamp(0.0, 1.0);
                    glass.magnify = lens[4].clamp(0.0, 0.3);
                    glass.backdrop = crate::paint::BackdropFilter::new(
                        lens[5..].as_chunks::<2>().0.iter().filter_map(|pair| {
                            let function =
                                *crate::paint::ColorFunction::ALL.get(pair[0].round() as usize)?;
                            let angle = function == crate::paint::ColorFunction::HueRotate;
                            Some((function, if angle { pair[1] } else { pair[1].max(0.0) }))
                        }),
                        glass.backdrop.pre(),
                    );
                    Some(glass)
                }
                (glass, _) => glass,
            }
        };
        // Inside its own offscreen pass the filter layer blurs it.
        let blur = if self.filtering.as_deref() == Some(id) {
            0.0
        } else {
            filter_blur(visual_value(&node, StyleKey::Filter, state))
        };
        if let Some(gradient) = paint_gradient(&background, rect) {
            if let Some(glass) = glass {
                target.glass(transform, rect, radius, Color::TRANSPARENT, &glass);
            }
            target.fill_gradient(transform, &gradient, &shape);
        } else {
            let bg = colour_from(&background);
            if let Some(glass) = glass {
                target.glass(transform, rect, radius, bg, &glass);
            } else if bg.components[3] > 0.0 && blur > 0.0 {
                // CSS `filter: blur()` of a solid box: a gaussian-blurred rounded rectangle.
                let area = rect.inflate(blur * 3.0 + 1.0, blur * 3.0 + 1.0);
                target.box_shadow(transform, area, rect, bg, radius, blur, false);
            } else if bg.components[3] > 0.0 {
                target.fill(Fill::NonZero, transform, bg, &shape);
            }
        }
        // CSS multiple backgrounds: `backgroundLayers` lie over `background`, the first on top.
        if let Some(layers) = visual_value(&node, StyleKey::BackgroundLayers, state).as_array() {
            for layer in layers.rev() {
                let vector = background_vector(layer);
                if let Some(gradient) = paint_gradient(&vector, rect) {
                    target.fill_gradient(transform, &gradient, &shape);
                } else {
                    let colour = colour_from(&vector);
                    if colour.components[3] > 0.0 {
                        target.fill(Fill::NonZero, transform, colour, &shape);
                    }
                }
            }
        }
        if shadows.iter().any(|shadow| shadow.inset) {
            let padding_box = BoxRect::new(
                rect.x0 + border[3],
                rect.y0 + border[0],
                (rect.x1 - border[1]).max(rect.x0 + border[3]),
                (rect.y1 - border[2]).max(rect.y0 + border[0]),
            );
            let inner_radius = (radius - border.iter().copied().fold(0.0, f64::max)).max(0.0);
            target.push_clip(
                Fill::NonZero,
                transform,
                &RoundedRect::from_rect(padding_box, inner_corner_radii(radii, border)),
            );
            for shadow in shadows.iter().rev().filter(|shadow| shadow.inset) {
                paint_inset_shadow(target, transform, padding_box, inner_radius, shadow);
            }
            target.pop_layer();
        }
        if border.iter().any(|width| *width > 0.0) {
            let border_vector = animated.get("borderColor").map_or_else(
                || paint_vector(visual_value(&node, StyleKey::BorderColor, state), "#e4e4e7"),
                |values| values.to_vec(),
            );
            let border_gradient = paint_gradient(&border_vector, rect);
            let border_color = vector_colour(&border_vector);
            let border_rgba = border_color.to_rgba8();
            let border_quantized =
                Color::from_rgba8(border_rgba.r, border_rgba.g, border_rgba.b, border_rgba.a);
            let border_style = visual_string(&node, StyleKey::BorderStyle, "solid", state);
            let uniform = border
                .iter()
                .all(|width| (*width - border[0]).abs() < f64::EPSILON);
            if matches!(border_style, "none" | "hidden") {
                // Layout still reserves borderWidth; only the paint is suppressed.
            } else if let (Some(gradient), "solid") = (&border_gradient, border_style) {
                // Gradient borders fill the ring between the border and padding
                // boxes (CSS border-image with a gradient source).
                let inner = BoxRect::new(
                    rect.x0 + border[3],
                    rect.y0 + border[0],
                    (rect.x1 - border[1]).max(rect.x0 + border[3]),
                    (rect.y1 - border[2]).max(rect.y0 + border[0]),
                );
                let mut ring = vello::kurbo::Shape::to_path(&shape, 0.1);
                ring.extend(vello::kurbo::Shape::path_elements(
                    &RoundedRect::from_rect(inner, inner_corner_radii(radii, border)),
                    0.1,
                ));
                target.push_clip(Fill::EvenOdd, transform, &ring);
                target.fill_gradient(transform, gradient, &shape);
                target.pop_layer();
            } else if uniform
                && border_gradient.as_ref().is_some_and(|gradient| {
                    paint_gradient_styled_border(
                        target,
                        transform,
                        rect,
                        radius,
                        border[0],
                        border_style,
                        gradient,
                    )
                })
            {
            } else if uniform && border_style != "solid" {
                // A border is an outline drawn inside the border box.
                paint_outline(
                    target,
                    transform,
                    rect,
                    radius,
                    Outline {
                        width: border[0],
                        offset: -border[0],
                        radius_override: None,
                        color: border_quantized,
                        style: border_style,
                    },
                );
            } else if let Some(sides) = side_colors(
                visual_value(&node, StyleKey::BorderColors, state),
                border_color,
            ) && border_style == "solid"
            {
                paint_side_coloured_border(target, transform, &shape, border, sides);
            } else if uniform {
                let width = border[0];
                target.stroke(
                    &css_stroke(width),
                    transform,
                    border_color,
                    &RoundedRect::from_rect(
                        rect.inset(-width / 2.0),
                        inner_corner_radii(radii, [width / 2.0; 4]),
                    ),
                );
            } else {
                // Per-side widths: the border is the ring between the border box and
                // the padding box, so a rounded corner keeps its arc even when the
                // adjacent sides differ (or one of them is 0), as CSS paints it.
                target.fill_ring(transform, &shape, border, border_color);
            }
        }
        // The window's focus ring is only the source of a focus stop's (below), never its own.
        let outline_state = if id == self.root {
            VisualState {
                focused: false,
                focus_visible: false,
                ..state
            }
        } else {
            state
        };
        let outline_width =
            visual_number(&node, StyleKey::OutlineWidth, 0.0, outline_state).max(0.0) as f64;
        if outline_width > 0.0 {
            paint_outline(
                target,
                transform,
                rect,
                radius,
                Outline {
                    width: outline_width,
                    offset: visual_number(&node, StyleKey::OutlineOffset, 0.0, outline_state)
                        as f64,
                    radius_override: visual_optional_number(
                        &node,
                        StyleKey::OutlineRadius,
                        outline_state,
                    ),
                    color: visual_color(&node, StyleKey::OutlineColor, "#a1a1aa", outline_state),
                    style: visual_string(&node, StyleKey::OutlineStyle, "solid", outline_state),
                },
            );
        }
        if node.is_text() {
            // Text keeps the lines it was laid out in while its box animates (no stretch).
            let rect = laid_out;
            let ime_display = self.ime_display(id);
            let render_node: &Node = ime_display.as_ref().map_or(&*node, |display| &display.node);
            if ime_display.is_some() {
                self.text.prepare(render_node);
            }
            let pad = node.insets(StyleKey::Padding);
            let available_width =
                (rect.width() - pad[1] as f64 - pad[3] as f64 - border[1] - border[3]).max(0.0)
                    as f32;
            // An `Input`'s one line aligns in its content box and scrolls in it (caret in view).
            let field_scroll = self.input_scroll_x(id);
            let content_left = rect.x0 + pad[3] as f64 + border[3];
            let (tw, th) = self.text.measure(
                render_node.key,
                if matches!(node.kind.as_str(), "text" | "markdown" | "textarea") {
                    Some(available_width)
                } else {
                    None
                },
            );
            let gutter = f64::from(self.text.code_gutter_width(&node));
            let mut x = rect.x0 + pad[3] as f64 + border[3] + gutter
                - if node.kind == "code" { scroll_x } else { 0.0 }
                - field_scroll;
            let y = if matches!(node.kind.as_str(), "text" | "markdown" | "code") {
                rect.y0 + pad[0] as f64 + border[0]
            } else if node.kind == "textarea" {
                rect.y0 + pad[0] as f64 + border[0] - scroll
            } else {
                rect.y0 + (rect.height() - th as f64) / 2.0
            };
            let ink = if matches!(node.kind.as_str(), "text" | "markdown") && !clips_overflow(&node)
            {
                f64::from(node.font_size(14.0))
            } else {
                0.0
            };
            let visible_text_y = (
                clip.y0.max(rect.y0 - ink) - y,
                clip.y1.min(rect.y1 + ink) - y,
            );
            if node.kind == "button" {
                x = rect.x0 + (rect.width() - tw as f64) / 2.0;
            }
            let foreground_vector = animated.get("foreground").cloned().or_else(|| {
                let value = visual_value(&node, StyleKey::Foreground, state);
                value.is_object().then(|| background_vector(value))
            });
            let foreground_gradient = foreground_vector
                .as_deref()
                .filter(|_| {
                    matches!(node.kind.as_str(), "text" | "button") && ime_display.is_none()
                })
                .and_then(|values| paint_gradient(values, rect));
            let foreground = if let Some(values) = &foreground_vector {
                color(&hex_of(vector_colour(values)))
            } else if matches!(node.kind.as_str(), "input" | "textarea")
                && render_node
                    .extra()
                    .value
                    .as_deref()
                    .unwrap_or("")
                    .is_empty()
            {
                visual_color(&node, StyleKey::PlaceholderColor, "#a1a1aa", state)
            } else if matches!(node.kind.as_str(), "text" | "markdown" | "code") {
                self.resolved_text_foreground(id, "#18181b")
            } else {
                visual_color(&node, StyleKey::Foreground, "#18181b", state)
            };
            // The shadow is ink overflow: it may extend past the text box by its
            // own offset, so it gets a clip grown by that offset instead of the
            // node clip used for the glyphs themselves.
            if matches!(node.kind.as_str(), "text" | "button" | "input" | "textarea")
                && ime_display.is_none()
                && let Some(shadow) = animated.get("textShadow").map_or_else(
                    || text_shadow(&node, state),
                    |values| text_shadow_from(values),
                )
            {
                let (dx, dy, blur) = (shadow.0, shadow.1, shadow.2);
                // A gaussian of sigma = blur / 2 is invisible past 3 sigma.
                let reach = (blur * 1.5).ceil() + ink;
                let shadow_clip = BoxRect::new(
                    rect.x0 + dx.min(0.0) - reach,
                    rect.y0 + dy.min(0.0) - reach,
                    rect.x1 + dx.max(0.0) + reach,
                    rect.y1 + dy.max(0.0) + reach,
                );
                target.push_clip(Fill::NonZero, transform, &shadow_clip);
                self.text
                    .draw_shadow(target, render_node, (x + dx, y + dy), shadow.3, blur, scale);
                target.pop_layer();
            }
            // CSS: glyphs are ink overflow. A text box clips them only with `overflow: hidden`;
            // otherwise accents over capitals and descenders paint past a tight `line-height`.
            let ink_overflow =
                matches!(node.kind.as_str(), "text" | "markdown") && !clips_overflow(&node);
            // A plain text whose lines fit its box paints inside that clip anyway (ink reaches
            // less than a font size past the box): no clip layer, which costs a layer per text.
            let text_clip = !(node.kind == "text" && ink_overflow && ime_display.is_none() && {
                let (width, height) = self.text.measure(render_node.key, Some(available_width));
                f64::from(width) <= rect.width() + 0.5 && f64::from(height) <= rect.height() + 0.5
            });
            if text_clip && ink_overflow {
                let reach = f64::from(node.font_size(14.0));
                target.push_clip(Fill::NonZero, transform, &rect.inflate(reach, reach));
            } else if text_clip
                && node.kind == "input"
                && self.input_overflows(&render_node.id, available_width)
            {
                // A line wider than the field scrolls inside its content box, as in a browser
                // (the padding stays clear on both sides).
                let right = (rect.x1 - pad[1] as f64 - border[1]).max(content_left);
                target.push_clip(
                    Fill::NonZero,
                    transform,
                    &BoxRect::new(content_left, rect.y0, right, rect.y1),
                );
            } else if text_clip {
                target.push_clip(Fill::NonZero, transform, &shape);
            }
            let code_source_clip = (node.kind == "code").then(|| {
                let left = rect.x0 + pad[3] as f64 + border[3] + gutter;
                let right = (rect.x1 - pad[1] as f64 - border[1]).max(left);
                BoxRect::new(left, rect.y0, right, rect.y1)
            });
            if node.kind == "markdown" {
                self.text.draw_markdown_blocks(
                    target,
                    render_node,
                    (x, y),
                    available_width,
                    scale,
                    visible_text_y,
                );
            }
            if let Some(source_clip) = code_source_clip {
                target.push_clip(Fill::NonZero, transform, &source_clip);
            }
            if matches!(node.kind.as_str(), "text" | "markdown" | "code") {
                let wrap_width = (node.kind != "code").then_some(available_width);
                let visible_markdown_bytes = (node.kind == "markdown")
                    .then(|| {
                        self.text.markdown_visible_byte_range(
                            render_node.key,
                            available_width,
                            visible_text_y,
                        )
                    })
                    .flatten();
                if let Some(highlights) = self.highlight_ranges.get(id) {
                    for highlight in highlights {
                        if visible_markdown_bytes.as_ref().is_some_and(|visible| {
                            highlight.range.end <= visible.start
                                || highlight.range.start >= visible.end
                        }) {
                            continue;
                        }
                        for wash in self.text.range_rects(
                            render_node.key,
                            highlight.range.start,
                            highlight.range.end,
                            wrap_width,
                        ) {
                            target.fill(
                                Fill::NonZero,
                                transform,
                                highlight.color,
                                &BoxRect::new(x + wash.x0, y + wash.y0, x + wash.x1, y + wash.y1),
                            );
                        }
                    }
                }
            }
            if matches!(node.kind.as_str(), "text" | "markdown" | "code")
                && let Some((start, end)) = self.static_selection_range_for(id)
            {
                for selection in self.text_range_rects(
                    &node,
                    &node.text,
                    start,
                    end,
                    (node.kind != "code").then_some(available_width),
                ) {
                    target.fill(
                        Fill::NonZero,
                        transform,
                        self.selection_paint(&node, state),
                        &BoxRect::new(
                            x + selection.x0,
                            y + selection.y0,
                            x + selection.x1,
                            y + selection.y1,
                        ),
                    );
                }
            }
            if code_source_clip.is_some() {
                target.pop_layer();
            }
            if matches!(node.kind.as_str(), "input" | "textarea")
                && self.focused.as_deref() == Some(id)
                && ime_display.is_none()
                && let Some((start, end)) = self.selected_range()
            {
                let wrap_width = field_wrap_width(&node, available_width);
                for selection in self.selection_rects(id, start, end, wrap_width) {
                    target.fill(
                        Fill::NonZero,
                        transform,
                        self.selection_paint(&node, state),
                        &BoxRect::new(
                            x + selection.x0,
                            y + selection.y0,
                            x + selection.x1,
                            y + selection.y1,
                        ),
                    );
                }
            }
            if let Some(display) = &ime_display {
                let wrap_width = field_wrap_width(&node, available_width);
                if let Some((anchor, caret)) = display.cursor_range
                    && anchor != caret
                {
                    for selection in self.text_range_rects(
                        &display.node,
                        &display.value,
                        anchor.min(caret),
                        anchor.max(caret),
                        wrap_width,
                    ) {
                        target.fill(
                            Fill::NonZero,
                            transform,
                            self.selection_paint(&node, state),
                            &BoxRect::new(
                                x + selection.x0,
                                y + selection.y0,
                                x + selection.x1,
                                y + selection.y1,
                            ),
                        );
                    }
                }
                for marked in self.text_range_rects(
                    &display.node,
                    &display.value,
                    display.marked_range.0,
                    display.marked_range.1,
                    wrap_width,
                ) {
                    let underline_y = y + marked.y1 - 1.0;
                    target.fill(
                        Fill::NonZero,
                        transform,
                        visual_color(&node, StyleKey::CaretColor, "#18181b", state),
                        &BoxRect::new(x + marked.x0, underline_y, x + marked.x1, underline_y + 1.0),
                    );
                }
            }
            let text_area = crate::text::TextDrawArea {
                // Code paint owns the gutter and horizontal scroll offset.
                // Keep its paint origin fixed at the content box so line
                // numbers do not slide away when the code scrolls.
                origin: if node.kind == "code" {
                    (x - gutter + scroll_x, y)
                } else {
                    (x, y)
                },
                width: available_width,
                visible_y: visible_text_y,
                scroll_x: if node.kind == "code" { scroll_x } else { 0.0 },
                editing: self.focused.as_deref() == Some(id),
            };
            if let Some(gradient) = &foreground_gradient {
                self.text
                    .draw_gradient(target, render_node, text_area, gradient, transform, scale);
            } else {
                self.text
                    .draw(target, render_node, text_area, foreground, scale);
            }
            let decoration = self.text_decoration_for(id);
            if decoration != "none" {
                let paint = self.text_decoration_paint_for(id);
                if let Some(source_clip) = code_source_clip {
                    target.push_clip(Fill::NonZero, transform, &source_clip);
                }
                let display_text = render_node.display_text();
                if !display_text.is_empty() {
                    let wrap_width = matches!(
                        node.kind.as_str(),
                        "text" | "markdown" | "textarea" | "input"
                    )
                    .then_some(available_width);
                    let thickness = paint.thickness.unwrap_or_else(|| {
                        f64::from((node.font_size(14.0) * 0.06).clamp(1.0, 2.0))
                    });
                    let line_color = paint.color.unwrap_or(foreground);
                    for line in
                        self.text
                            .range_rects(render_node.key, 0, display_text.len(), wrap_width)
                    {
                        let line_y = match decoration.as_str() {
                            // With an offset: that far below the line's baseline (CSS).
                            "underline" => match paint.offset.and_then(|offset| {
                                self.text
                                    .line_baseline(
                                        render_node.key,
                                        (line.y0 + line.y1) * 0.5,
                                        wrap_width,
                                    )
                                    .map(|baseline| baseline + offset)
                            }) {
                                Some(top) => y + top,
                                None => y + line.y1 - thickness,
                            },
                            "overline" => y + line.y0,
                            "line-through" => y + (line.y0 + line.y1) * 0.5 - thickness * 0.5,
                            _ => continue,
                        };
                        crate::text::draw_decoration(
                            target,
                            transform,
                            line_color,
                            x + line.x0,
                            x + line.x1,
                            line_y,
                            thickness,
                            paint.style,
                        );
                    }
                }
                if code_source_clip.is_some() {
                    target.pop_layer();
                }
            }
            if matches!(node.kind.as_str(), "input" | "textarea")
                && self.focused.as_deref() == Some(id)
                && self.user_select_mode(id) != UserSelectMode::None
                && (ime_display.is_some() || self.caret_visible())
            {
                let caret = if let Some(display) = &ime_display {
                    display.cursor_range.map(|(_, caret)| caret)
                } else {
                    let value = node.extra().value.as_deref().unwrap_or("");
                    Some(floor_boundary(value, self.caret.min(value.len())))
                };
                if let Some(caret) = caret {
                    let value = ime_display
                        .as_ref()
                        .map(|display| display.value.as_str())
                        .unwrap_or_else(|| node.extra().value.as_deref().unwrap_or(""));
                    let edit = EditLayout {
                        node: render_node.clone(),
                        value: value.to_string(),
                        caret,
                    };
                    let wrap_width = field_wrap_width(&node, available_width);
                    if let Some(cursor) = self.field_caret_rect(&edit, wrap_width) {
                        let content_right = rect.x1 - pad[1] as f64 - border[1];
                        let cx =
                            (x + cursor.x0).clamp(content_left, content_right.max(content_left));
                        let cy0 = y + cursor.y0;
                        let cy1 = y + cursor.y1;
                        target.fill(
                            Fill::NonZero,
                            transform,
                            visual_color(&node, StyleKey::CaretColor, "#18181b", state),
                            &BoxRect::new(cx, cy0, cx + 1.0, cy1.max(cy0 + 1.0)),
                        );
                    }
                }
            }
            if text_clip {
                target.pop_layer();
            }
        }
        if node.kind == "svg"
            && let Some(scene) = self.svgs.get(id).cloned()
        {
            crate::svg::draw(
                target,
                &scene,
                rect,
                self.current_foreground(id, own_foreground(&node, "#18181b", state)),
                self.dark_scheme,
                scale,
                self.svg_frame,
            );
        }
        if node.kind == NodeKind::Canvas {
            self.paint_canvas(&node, rect, transform, target);
        }
        if node.kind == "slider" {
            slider::paint_slider(target, &node, rect, transform, state, &animated, radii);
        }
        if node.kind == "image" {
            if let Some(key) = image_cache_key(&node) {
                self.image_painted(&node, key, rect, target.node_transform() * transform);
                if !self.animated_images.is_empty() && self.paint_animation(&node, key) {
                    target.cache_taint();
                }
            }
            // Placed by the image's own size: pixels decoded smaller are stretched over it. An
            // animated image past its first frame shows the frame it is on.
            let cached = image_cache_key(&node).and_then(|key| {
                let (width, height) = self.images.natural(key)?;
                let (key, image) = match self
                    .image_animations
                    .get(&node.id)
                    .and_then(|animation| animation.frame_for(key))
                {
                    Some(frame) => frame,
                    None => (key, self.images.get(key)?),
                };
                Some((key, image, f64::from(width), f64::from(height)))
            });
            // Clip only where the picture can leave its box (cover, rounded
            // corners): an antialiased clip on the image's own antialiased edge
            // multiplies the two coverages and leaves a fractional edge half as
            // strong as it should be.
            let clipped = cached.is_none_or(|(_, _, width, height)| {
                let sx = rect.width() / width;
                let sy = rect.height() / height;
                let r = shape.radii();
                let rounded = [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
                    .iter()
                    .any(|v| *v > 0.0);
                rounded
                    || (node.extra().fit.as_str() != "fill"
                        && node.extra().fit.as_str() != "contain"
                        && (sx - sy).abs() > 1e-9)
            });
            if clipped {
                target.push_clip(Fill::NonZero, transform, &shape);
            }
            // An SVG following the node's colour or the window's scheme: its pixels in them.
            let variant =
                cached
                    .filter(|_| !self.svg_images.is_empty())
                    .and_then(|(key, image, ..)| {
                        let scene = self.svg_images.get(key)?;
                        let foreground = self
                            .current_foreground(id, own_foreground(&node, "currentColor", state));
                        crate::svg::image_variant(
                            scene,
                            (image.width, image.height),
                            foreground,
                            self.dark_scheme,
                            self.svg_frame,
                        )
                    });
            let cached = match &variant {
                Some((key, image)) => {
                    cached.map(|(_, _, width, height)| (key.as_str(), image, width, height))
                }
                None => cached,
            };
            if let Some((key, image, width, height)) = cached {
                let sx = rect.width() / width;
                let sy = rect.height() / height;
                // CSS object-fit: fill stretches each axis; contain/cover keep the ratio.
                let (mut fx, mut fy) = match node.extra().fit.as_str() {
                    "fill" => (sx, sy),
                    "contain" => (sx.min(sy), sx.min(sy)),
                    _ => (sx.max(sy), sx.max(sy)),
                };
                let tx = rect.x0 + (rect.width() - width * fx) / 2.0;
                let ty = rect.y0 + (rect.height() - height * fy) / 2.0;
                if f64::from(image.width) != width || f64::from(image.height) != height {
                    fx *= width / f64::from(image.width);
                    fy *= height / f64::from(image.height);
                }
                // A shell icon drawn below its natural frame takes a frame of the size it is
                // drawn at, transforms included.
                #[cfg(target_os = "windows")]
                let (key, image, fx, fy) = if node.extra().image.is_none()
                    && crate::exe_icon::is_icon_path(&node.extra().src)
                {
                    let [a, b, c, d, ..] = target.node_transform().as_coeffs();
                    let (entries, animating) = (&self.entries, &self.animating);
                    self.icon_frames.sized(
                        &mut self.remote_requests,
                        (id, &node.extra().src, self.motion_time_ms),
                        (
                            scale * (a * a + b * b).sqrt(),
                            scale * (c * c + d * d).sqrt(),
                        ),
                        || {
                            !animating.is_empty()
                                && std::iter::successors(entries.key(id), |&key| {
                                    entries[key].parent
                                })
                                .any(|key| entries[key].animates())
                        },
                        (key, image, fx, fy),
                    )
                } else {
                    (key, image, fx, fy)
                };
                target.draw_image(
                    key,
                    image,
                    transform * Affine::translate((tx, ty)) * Affine::scale_non_uniform(fx, fy),
                );
            } else {
                target.fill(
                    Fill::NonZero,
                    transform,
                    visual_color(&node, StyleKey::PlaceholderBackground, "#f4f4f5", state),
                    &shape,
                );
            }
            if clipped {
                target.pop_layer();
            }
        }
        if node.kind == "video"
            && let Some(frame) = self.video_frames.get(&node.id)
            && frame.width > 0
            && frame.height > 0
        {
            // CSS object-fit, `contain` by default for video: the picture keeps its
            // ratio inside the box, the rest shows the element's background.
            let sx = rect.width() / f64::from(frame.width);
            let sy = rect.height() / f64::from(frame.height);
            let (fx, fy) = match node.extra().fit.as_str() {
                "fill" => (sx, sy),
                "cover" => (sx.max(sy), sx.max(sy)),
                "none" => (1.0, 1.0),
                _ => (sx.min(sy), sx.min(sy)),
            };
            let r = shape.radii();
            let clipped = [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
                .iter()
                .any(|v| *v > 0.0)
                || f64::from(frame.width) * fx > rect.width() + 0.01
                || f64::from(frame.height) * fy > rect.height() + 0.01;
            if clipped {
                target.push_clip(Fill::NonZero, transform, &shape);
            }
            let tx = rect.x0 + (rect.width() - f64::from(frame.width) * fx) / 2.0;
            let ty = rect.y0 + (rect.height() - f64::from(frame.height) * fy) / 2.0;
            let [a, b, c, d, ..] = transform.as_coeffs();
            let (scale_x, scale_y) = ((a * a + b * b).sqrt(), (c * c + d * d).sqrt());
            self.video_painted.insert(node.id.clone());
            self.video_display.insert(
                node.id.clone(),
                (
                    (f64::from(frame.width) * fx * scale_x).ceil().max(1.0) as u32,
                    (f64::from(frame.height) * fy * scale_y).ceil().max(1.0) as u32,
                ),
            );
            target.draw_video(
                &node.id,
                frame,
                transform * Affine::translate((tx, ty)) * Affine::scale_non_uniform(fx, fy),
            );
            if clipped {
                target.pop_layer();
            }
        }
        if node.kind == "surface" && rect.width() > 0.0 && rect.height() > 0.0 {
            self.surface_painted.insert(node.id.clone());
            // Frames fill the box: the producer renders at its size in device pixels.
            if let Some((frame, flipped)) = self.surface_frames.get(&node.id) {
                let (mut sx, mut sy) = (
                    rect.width() / f64::from(frame.width.max(1)),
                    rect.height() / f64::from(frame.height.max(1)),
                );
                // While the box is being resized (a soft keyboard opening or closing) the last
                // picture is the old size until the producer renders the new one. Stretched, it
                // jumped; it is drawn at its own pixel scale instead, from the top-left, cut to the
                // box, and the next frame fills the box again.
                let (fits_x, fits_y) = (
                    (f64::from(frame.width) - rect.width() * scale).abs() <= 2.0,
                    (f64::from(frame.height) - rect.height() * scale).abs() <= 2.0,
                );
                let resizing = !(fits_x && fits_y) && scale > 0.0;
                if resizing {
                    let uniform = if fits_x {
                        sx
                    } else if fits_y {
                        sy
                    } else {
                        1.0 / scale
                    };
                    (sx, sy) = (uniform, uniform);
                    let clip_rect = BoxRect::new(rect.x0, rect.y0, rect.x1, rect.y1);
                    target.push_clip(Fill::NonZero, transform, &clip_rect);
                }
                let place = if *flipped {
                    Affine::translate((rect.x0, rect.y1)) * Affine::scale_non_uniform(sx, -sy)
                } else {
                    Affine::translate((rect.x0, rect.y0)) * Affine::scale_non_uniform(sx, sy)
                };
                target.draw_image(&format!("surface:{}", node.id), frame, transform * place);
                if resizing {
                    target.pop_layer();
                }
            }
            target.draw_surface(
                &node.id,
                transform * Affine::translate((rect.x0, rect.y0)),
                (rect.width(), rect.height()),
            );
        }
        if node.kind == NodeKind::Scene
            && rect.width() > 0.0
            && rect.height() > 0.0
            && let Some(frame) = self.scene_frames.get(&node.id)
        {
            // Rendered at the box's size in device pixels: it fills the box, cut to its corners.
            let r = shape.radii();
            let rounded = [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
                .iter()
                .any(|v| *v > 0.0);
            if rounded {
                target.push_clip(Fill::NonZero, transform, &shape);
            }
            let place = Affine::translate((rect.x0, rect.y0))
                * Affine::scale_non_uniform(
                    rect.width() / f64::from(frame.width.max(1)),
                    rect.height() / f64::from(frame.height.max(1)),
                );
            target.draw_image(&format!("scene:{}", node.id), frame, transform * place);
            if rounded {
                target.pop_layer();
            }
        }
        self.paint_box_children(
            (id, &node),
            (rect, border, radii),
            scrolled,
            (offset, scale, clip),
            false,
            target,
        );
        if node.kind == "diff" {
            let pad = node.insets(StyleKey::Padding);
            let inner = (
                rect.x0 + pad[3] as f64 + border[3],
                rect.y0 + pad[0] as f64 + border[0],
            );
            target.push_clip(Fill::NonZero, transform, &shape);
            self.text.draw_diff(
                target,
                &node,
                DiffPaintArea {
                    rect,
                    clip: clip.intersect(rect),
                    origin: inner,
                },
                visual_color(&node, StyleKey::Foreground, "#18181b", state),
                DiffPaintDecorations {
                    selection: self.static_selection_range_for(id),
                    selection_color: self.selection_paint(&node, state),
                    highlights: self
                        .highlight_ranges
                        .get(id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                },
                scale,
            );
            target.pop_layer();
        }
        // CSS `scrollbar-width`: `none` keeps the box scrollable without a bar.
        let bar = scrollbar_width(&node);
        if matches!(node.kind.as_str(), "scroll" | "textarea") && scroll_max > 0.0 && bar > 0.0 {
            let track = rect.height() - 12.0;
            let thumb = (track * rect.height() / (rect.height() + scroll_max)).max(28.0);
            let top = rect.y0 + 6.0 + (track - thumb) * scroll / scroll_max;
            // On the left of a right-to-left box, as a browser puts it.
            let x0 = if node.rtl() {
                rect.x0 + 3.0
            } else {
                rect.x1 - 3.0 - bar
            };
            target.fill(
                Fill::NonZero,
                transform,
                visual_color(&node, StyleKey::ScrollbarColor, "#d4d4d8", state),
                &RoundedRect::new(x0, top, x0 + bar, top + thumb, bar / 2.0),
            );
        }
        if matches!(node.kind.as_str(), "scroll" | "textarea") && scroll_max_x > 0.0 && bar > 0.0 {
            let track = rect.width() - 12.0;
            let thumb = (track * rect.width() / (rect.width() + scroll_max_x))
                .max(28.0)
                .min(track);
            let left = rect.x0 + 6.0 + (track - thumb) * scroll_x / scroll_max_x;
            target.fill(
                Fill::NonZero,
                transform,
                visual_color(&node, StyleKey::ScrollbarColor, "#d4d4d8", state),
                &RoundedRect::new(
                    left,
                    rect.y1 - 3.0 - bar,
                    left + thumb,
                    rect.y1 - 3.0,
                    bar / 2.0,
                ),
            );
        }
        // A scroll area `navigateFocus` rests on styles no ring, being no control: it gets the
        // one a control gets from the theme, which the window carries in its `focusVisible`,
        // inside its edge, over what it shows (a page-wide area has no room outside).
        if self.focus_visible
            && self.is_focus_stop(id)
            && visual_number(&node, StyleKey::OutlineWidth, 0.0, state) <= 0.0
        {
            let window = &self.entries[&self.root].node;
            let ring = VisualState {
                focus_visible: true,
                ..VisualState::default()
            };
            let width = visual_number(window, StyleKey::OutlineWidth, 0.0, ring).max(0.0) as f64;
            if width > 0.0 {
                paint_outline(
                    target,
                    transform,
                    rect,
                    radius,
                    Outline {
                        width,
                        offset: -width,
                        radius_override: visual_optional_number(
                            window,
                            StyleKey::OutlineRadius,
                            ring,
                        ),
                        color: visual_color(window, StyleKey::OutlineColor, "#a1a1aa", ring),
                        style: visual_string(window, StyleKey::OutlineStyle, "solid", ring),
                    },
                );
            }
        }
        if let Some(mask) = &mask {
            target.pop_mask(transform, rect, mask);
        }
        if opacity_layer {
            target.pop_layer();
        }
    }
    /// Hover changes the paint of the entering and leaving nodes and of what inherits from
    /// them (`currentColor`, `groupHover`, `textDecoration`, opacity). A retained node's
    /// change repaints its subtree; one `paint_node` does not retain (`paints_retained`)
    /// would leave its children reused, so its change repaints the frame whole.
    fn invalidate_hover_paint(&mut self, previous: &[String], next: &[String]) {
        self.dirty.paint = true;
        if self.dirty.full_paint {
            return;
        }
        let previous_set: HashSet<&str> = previous.iter().map(String::as_str).collect();
        let next_set: HashSet<&str> = next.iter().map(String::as_str).collect();
        let changed = previous_set
            .iter()
            .filter(|id| !next_set.contains(*id))
            .chain(next_set.iter().filter(|id| !previous_set.contains(*id)));
        for &id in changed {
            if self
                .entries
                .get(id)
                .is_some_and(|entry| !entry.children.is_empty() && !paints_retained(entry))
            {
                self.dirty.full_paint = true;
                return;
            }
            self.mark_paint_changed(id);
        }
    }

    /// Recomputes `hover_styled`; repaints only when that set changes.
    fn refresh_hover_chain(&mut self) {
        self.refresh_hover_chain_path();
    }

    /// `refresh_hover_chain`, giving back the hover path it walked while the hover state it
    /// was walked in still holds (neither `hover_styled` nor `group_hovered` changed): a
    /// transform styled by hover may move what the pointer is over.
    fn refresh_hover_chain_path(&mut self) -> Option<Vec<String>> {
        let path = self.hover_path();
        // A disabled node and what it holds take no hover style: the path is open above it. A
        // portal layer's path starts at its root, below the nodes holding it.
        let layer_disabled = path
            .first()
            .is_some_and(|first| *first != self.root && self.layer_pointer(first).disabled);
        let mut open = if layer_disabled { 0 } else { path.len() };
        let mut next: Vec<String> = Vec::new();
        for (index, id) in path[..open].iter().enumerate() {
            let Some(entry) = self.entries.get(id.as_str()) else {
                continue;
            };
            if entry.node.disabled {
                open = index;
                break;
            }
            if entry.node.style.at(StyleKey::Hover).is_object() {
                next.push(id.clone());
            }
        }
        let mut unchanged = true;
        if next != self.hover_styled {
            let previous = std::mem::take(&mut self.hover_styled);
            self.invalidate_hover_paint(&previous, &next);
            self.hover_styled = next;
            unchanged = false;
        }
        // `group-hover:`: every `groupHover`-styled node inside a hovered `group` ancestor.
        let mut groups: Vec<String> = Vec::new();
        if !self.index.group_hover_styled.is_empty() {
            for id in &path[..open] {
                let Some(group) = self
                    .entries
                    .get(id)
                    .filter(|entry| entry.node.style.at(StyleKey::Group).as_bool() == Some(true))
                else {
                    continue;
                };
                let mut stack = vec![group.node.key];
                while let Some(current) = stack.pop() {
                    if let Some(entry) = self.entries.get(current) {
                        if entry.node.style.at(StyleKey::GroupHover).is_object() {
                            groups.push(entry.node.id.clone());
                        }
                        stack.extend(&entry.children);
                    }
                }
            }
        }
        if groups != self.group_hovered {
            let previous = std::mem::take(&mut self.group_hovered);
            self.invalidate_hover_paint(&previous, &groups);
            self.group_hovered = groups;
            unchanged = false;
        }
        unchanged.then_some(path)
    }

    /// Root-to-leaf ids of the deepest node under the pointer, whatever its kind.
    pub(crate) fn hover_path(&self) -> Vec<String> {
        self.hover_path_marked()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    /// [`Self::hover_path`], each id with whether its own rect (after offsets and transforms)
    /// contains the pointer: an ancestor is on the path also when only an overflowing descendant
    /// is under it. The path starts at the root, or at the portal root whose layer was hit.
    fn hover_path_marked(&self) -> Vec<(String, bool)> {
        self.hit_path_at(self.mouse, None)
    }

    /// [`Self::hover_path_marked`] at `point`, seeing through the subtree `skip` (an element
    /// being dragged, as a browser's drag image is not hit).
    fn hit_path_at(&self, point: (f64, f64), skip: Option<NodeKey>) -> Vec<(String, bool)> {
        if !self.entries.contains_key(&self.root) {
            return Vec::new();
        }
        let root_rect = self.entries[&self.root].rect;
        let portals = &self.portal_order;
        for portal in portals.iter().rev() {
            let layer = self.layer_pointer(portal);
            if layer.inert {
                continue;
            }
            if let Some(path) = self.hover_path_in(
                portal,
                self.ancestor_scroll_offset(portal),
                self.portal_clip(portal, root_rect),
                point.into(),
                layer.pass,
                skip,
            ) {
                return path;
            }
        }
        self.hover_path_in(
            &self.root,
            Vec2::ZERO,
            root_rect,
            point.into(),
            PointerPass::default(),
            skip,
        )
        .unwrap_or_default()
    }

    fn hover_path_in(
        &self,
        id: &str,
        offset: Vec2,
        clip: BoxRect,
        mouse: vello::kurbo::Point,
        pass: PointerPass,
        skip: Option<NodeKey>,
    ) -> Option<Vec<(String, bool)>> {
        let entry = self.entries.get(id)?;
        let (mouse, clip) = match self.hit_transform(id, offset) {
            Some(transform) => {
                let inverse = transform.inverse();
                (inverse * mouse, inverse.transform_rect_bbox(clip))
            }
            None => (mouse, clip),
        };
        if !self.may_hold(entry, offset, mouse)
            || skip == Some(entry.node.key)
            || entry.node.inert
            || entry.node.string(StyleKey::Display, "flex") == "none"
            || entry.node.kind.is_scene_entity()
        {
            return None;
        }
        let pass = self.pointer_pass(entry, pass);
        let rect = Self::painted_rect(entry) + Vec2::new(-offset.x, -offset.y);
        let clips = clips_overflow(&entry.node);
        let clip = if clips { clip.intersect(rect) } else { clip };
        if !clip.contains(mouse) || (clips && !self.rounded_contains(id, rect, mouse)) {
            return None;
        }
        let y = mouse.y + offset.y + entry.scroll;
        let children = self.ordered_children(entry.node.key, &entry.children, Some((y, y)));
        for child in children.iter().rev() {
            if self.entries[child].node.portal && !entry.node.portal {
                continue;
            }
            if let Some(mut path) = self.hover_path_in(
                self.entries.id(*child),
                offset + Vec2::new(entry.scroll_x, entry.scroll) - self.sticky_shift(*child),
                clip,
                mouse,
                pass,
                skip,
            ) {
                path.insert(0, (id.to_string(), rect.contains(mouse)));
                return Some(path);
            }
        }
        (!pass.passes() && rect.contains(mouse) && self.rounded_contains(id, rect, mouse))
            .then(|| vec![(id.to_string(), true)])
    }

    /// Whether what `entry` and its subtree paint may lie under `mouse` (in its space, laid
    /// out at `offset`): within its bounds, or anywhere while a `layout` move in it runs.
    fn may_hold(&self, entry: &Entry, offset: Vec2, mouse: vello::kurbo::Point) -> bool {
        (entry.bounds + Vec2::new(-offset.x, -offset.y)).contains(mouse)
            || (!self.layout_hosts.is_empty() && self.layout_hosts.contains(&entry.node.key))
    }

    fn hit_root(&self, scroll_only: bool) -> Option<String> {
        self.hit_root_at(scroll_only, self.mouse.into())
    }

    fn hit_root_at(&self, scroll_only: bool, mouse: vello::kurbo::Point) -> Option<String> {
        let root_rect = self.entries[&self.root].rect;
        let portals = &self.portal_order;
        for portal in portals.iter().rev() {
            let layer = self.layer_pointer(portal);
            if !layer.takes_presses() {
                continue;
            }
            if let Some(id) = self.hit(
                portal,
                self.ancestor_scroll_offset(portal),
                self.portal_clip(portal, root_rect),
                scroll_only,
                mouse,
                layer.pass,
            ) {
                return Some(id);
            }
        }
        self.hit(
            &self.root,
            Vec2::ZERO,
            root_rect,
            scroll_only,
            mouse,
            PointerPass::default(),
        )
    }

    fn selectable_text_hit_root(&self) -> Option<String> {
        let root_rect = self.entries[&self.root].rect;
        let portals = &self.portal_order;
        for portal in portals.iter().rev() {
            let layer = self.layer_pointer(portal);
            if !layer.takes_presses() {
                continue;
            }
            match self.selectable_text_hit(
                portal,
                self.ancestor_scroll_offset(portal),
                self.portal_clip(portal, root_rect),
                layer.pass.hidden,
            ) {
                SelectableTextHit::Text(id) => return Some(id),
                SelectableTextHit::Blocked => return None,
                SelectableTextHit::Miss => {}
            }
        }
        match self.selectable_text_hit(&self.root, Vec2::ZERO, root_rect, false) {
            SelectableTextHit::Text(id) => Some(id),
            SelectableTextHit::Miss | SelectableTextHit::Blocked => None,
        }
    }

    /// `hidden`: the parent is `visibility: hidden` (a hidden text is not selected).
    fn selectable_text_hit(
        &self,
        id: &str,
        offset: Vec2,
        clip: BoxRect,
        hidden: bool,
    ) -> SelectableTextHit {
        let entry = &self.entries[id];
        if !(entry.bounds + Vec2::new(-offset.x, -offset.y)).contains(self.mouse)
            || entry.node.disabled
            || entry.node.inert
            || entry.node.string(StyleKey::Display, "flex") == "none"
        {
            return SelectableTextHit::Miss;
        }
        let hidden = self.hidden_in(entry, hidden);
        let rect = entry.rect + Vec2::new(-offset.x, -offset.y);
        let clip = if clips_overflow(&entry.node) {
            clip.intersect(rect)
        } else {
            clip
        };
        if !clip.contains(self.mouse) {
            return SelectableTextHit::Miss;
        }
        let children = self.hit_order(id, &entry.children);
        for child in children.iter().rev() {
            if self.entries[child].node.portal && !entry.node.portal {
                continue;
            }
            match self.selectable_text_hit(
                self.entries.id(*child),
                offset + Vec2::new(entry.scroll_x, entry.scroll) - self.sticky_shift(*child),
                clip,
                hidden,
            ) {
                SelectableTextHit::Text(id) => return SelectableTextHit::Text(id),
                SelectableTextHit::Blocked => return SelectableTextHit::Blocked,
                SelectableTextHit::Miss => {}
            }
        }
        if hidden {
            return SelectableTextHit::Miss;
        }
        if matches!(
            entry.node.kind.as_str(),
            "text" | "markdown" | "code" | "diff"
        ) && self.user_select_mode(id) != UserSelectMode::None
            && rect.contains(self.mouse)
        {
            return SelectableTextHit::Text(id.to_string());
        }
        if rect.contains(self.mouse)
            && (entry.node.interactive()
                || entry.node.string(StyleKey::PointerEvents, "auto") == "block"
                || entry.node.modal)
        {
            return SelectableTextHit::Blocked;
        }
        SelectableTextHit::Miss
    }

    pub(crate) fn selectable_text_at_pointer(&self) -> Option<String> {
        self.selectable_text_hit_root()
    }

    fn hit(
        &self,
        id: &str,
        offset: Vec2,
        clip: BoxRect,
        scroll_only: bool,
        mouse: vello::kurbo::Point,
        pass: PointerPass,
    ) -> Option<String> {
        let entry = &self.entries[id];
        let (mouse, clip) = match self.hit_transform(id, offset) {
            Some(transform) => {
                let inverse = transform.inverse();
                (inverse * mouse, inverse.transform_rect_bbox(clip))
            }
            None => (mouse, clip),
        };
        if !self.may_hold(entry, offset, mouse) {
            return None;
        }
        if entry.node.disabled
            || entry.node.inert
            || entry.node.string(StyleKey::Display, "flex") == "none"
        {
            return None;
        }
        let pass = self.pointer_pass(entry, pass);
        let rect = Self::painted_rect(entry) + Vec2::new(-offset.x, -offset.y);
        let clips = clips_overflow(&entry.node);
        let clip = if clips { clip.intersect(rect) } else { clip };
        if !clip.contains(mouse) || (clips && !self.rounded_contains(id, rect, mouse)) {
            return None;
        }
        let y = mouse.y + offset.y + entry.scroll;
        let children = self.ordered_children(entry.node.key, &entry.children, Some((y, y)));
        for child in children.iter().rev() {
            if self.entries[child].node.portal && !entry.node.portal {
                continue;
            }
            if let Some(id) = self.hit(
                self.entries.id(*child),
                offset + Vec2::new(entry.scroll_x, entry.scroll) - self.sticky_shift(*child),
                clip,
                scroll_only,
                mouse,
                pass,
            ) {
                return Some(id);
            }
        }
        if pass.passes() {
            return None;
        }
        let blocks_pointer = entry.node.string(StyleKey::PointerEvents, "auto") == "block";
        if !scroll_only
            && rect.contains(mouse)
            && let Some(target) = self.pointer_delegate(id)
        {
            return Some(target);
        }
        let eligible = if scroll_only {
            (matches!(entry.node.kind.as_str(), "scroll" | "textarea")
                && (entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0))
                || (entry.node.kind == "code" && entry.scroll_max_x > 0.0)
                || blocks_pointer
                || entry.node.modal
        } else {
            // A drag region is a target on its own (a widget body, a custom title
            // bar), so a press on it or its plain text can move the window.
            entry.node.interactive()
                || entry.node.kind == "markdown"
                || blocks_pointer
                || entry.node.drag_region
                // A pinch target (a map, a photo) takes the pointer like a pressable.
                || entry.node.pinch
        };
        (eligible && rect.contains(mouse) && self.rounded_contains(id, rect, mouse))
            .then(|| id.to_string())
    }
    /// Whether `mouse` falls inside `rect` without its rounded corners, as the node paints them:
    /// a round button does not take a press in the corners of its box.
    fn rounded_contains(&self, id: &str, rect: BoxRect, mouse: vello::kurbo::Point) -> bool {
        let entry = &self.entries[id];
        if !style_sets_anywhere(&entry.node, StyleKey::Radius) {
            return true;
        }
        let (state, track) = self.hit_motion(id, entry, StyleKey::Radius);
        let [a, b, c, d] = corner_radii_with(entry, track, state);
        vello::kurbo::Shape::contains(&RoundedRect::from_rect(rect, (a, b, c, d)), mouse)
    }

    /// What a hit test takes of `id`'s `key`: its state and the transition or animation showing,
    /// at rest where a press may style it (`resting_motion`).
    fn hit_motion<'a>(
        &self,
        id: &str,
        entry: &'a Entry,
        key: StyleKey,
    ) -> (VisualState, Option<&'a MotionTrack>) {
        let state = self.visual_state_for(id, &entry.node);
        if self.press_may_style(id, &entry.node) {
            resting_motion(entry, key, state)
        } else {
            (state, visual_motion(entry, key, state))
        }
    }
    /// With `pointerEvents: "delegate"`, presses on a node's own area go to its first
    /// enabled input or textarea, as a click on an HTML label reaches its field.
    fn pointer_delegate(&self, id: &str) -> Option<String> {
        let entry = self.entries.get(id)?;
        if entry.node.string(StyleKey::PointerEvents, "auto") != "delegate" {
            return None;
        }
        let mut stack: Vec<NodeKey> = entry.children.iter().rev().copied().collect();
        while let Some(child) = stack.pop() {
            let Some(node) = self.entries.get(child) else {
                continue;
            };
            if node.node.disabled
                || node.node.inert
                || node.node.string(StyleKey::Display, "flex") == "none"
            {
                continue;
            }
            if matches!(node.node.kind.as_str(), "input" | "textarea") {
                return Some(node.node.id.clone());
            }
            stack.extend(node.children.iter().rev());
        }
        None
    }

    /// A delegating node shows its focus state while the field it delegates to has focus.
    pub(crate) fn delegate_focused(&self, id: &str) -> bool {
        self.focused.as_deref().is_some_and(|focused| {
            focused != id && self.pointer_delegate(id).as_deref() == Some(focused)
        })
    }

    fn interactive(&self, id: &str) -> bool {
        self.entries
            .get(id)
            .is_some_and(|target| target.node.interactive())
            && self.enabled_chain(id)
    }
    /// No node from `id` up to the root is disabled, inert or `display: none`, and `id` is not
    /// `visibility: hidden` (the nearest box setting it says).
    fn enabled_chain(&self, id: &str) -> bool {
        let mut current = Some(id);
        let mut visibility_known = false;
        while let Some(current_id) = current {
            let Some(entry) = self.entries.get(current_id) else {
                return false;
            };
            if entry.node.disabled
                || entry.node.inert
                || entry.node.string(StyleKey::Display, "flex") == "none"
            {
                return false;
            }
            if !visibility_known && let Some(hidden) = self.own_hidden(entry) {
                if hidden {
                    return false;
                }
                visibility_known = true;
            }
            current = self.entries.parent_of(entry);
        }
        true
    }
    /// Whether `id` can hold keyboard focus now: a control or focus target, enabled and shown up
    /// to the root, and inside the active modal if there is one.
    fn takes_focus(&self, id: &str) -> bool {
        self.takes_focus_in(id, self.active_modal())
    }
    /// `takes_focus` with the active modal looked up once by the caller.
    fn takes_focus_in(&self, id: &str, modal: Option<&str>) -> bool {
        self.entries
            .get(id)
            .is_some_and(|entry| entry.node.takes_focus())
            && self.enabled_chain(id)
            && modal.is_none_or(|modal| self.is_descendant_of(id, modal))
    }
    fn accessibility_interactive(&self, id: &str) -> bool {
        !self.is_virtual_parked(id)
            && self.interactive(id)
            && self
                .active_modal()
                .is_none_or(|modal| self.is_descendant_of(id, modal))
    }
    fn accessibility_in_scope(&self, id: &str) -> bool {
        self.entries.contains_key(id)
            && !self.is_virtual_parked(id)
            && self
                .active_modal()
                .is_none_or(|modal| self.is_descendant_of(id, modal))
    }
    fn roving_group(&self, id: &str) -> Option<&str> {
        let group = self.entries.get(id)?.node.extra().roving_group.as_str();
        (!group.is_empty()).then_some(group).or_else(|| {
            self.entries[id]
                .node
                .extra()
                .control
                .as_ref()
                .map(|control| control.group.as_str())
                .filter(|group| !group.is_empty())
        })
    }
    /// The rows of `group` that take a key's focus, in order, with their top and bottom less
    /// `origin`: where they are laid out, however far their scroll area is scrolled.
    fn roving_rows(&self, group: &str, origin: f64) -> Vec<(String, f64, f64)> {
        self.order()
            .iter()
            .map(|&key| self.entries.id(key))
            .filter(|&row| {
                self.interactive(row)
                    && !self.is_virtual_parked(row)
                    && self.roving_group(row) == Some(group)
            })
            .map(|row| {
                let rect = self.entries[row].rect;
                (row.to_string(), rect.y0 - origin, rect.y1 - origin)
            })
            .collect()
    }
    /// The virtual list `scroll` is, if it is one.
    fn virtual_scroll(&self, scroll: Option<&str>) -> Option<NodeKey> {
        scroll
            .and_then(|scroll| self.entries.key(scroll))
            .filter(|&scroll| {
                let extra = self.entries[scroll].node.extra();
                extra.virtual_list.is_some()
                    || extra
                        .control
                        .as_ref()
                        .is_some_and(|control| control.role == "virtualList")
            })
    }
    /// Where a grid's `rows` span, laid out from `origin`, and whether a virtual list holds rows
    /// it has not mounted before and after them: its spacers stand for those, and have no
    /// height once every row on that side is mounted.
    fn roving_extent(
        &self,
        scroll: Option<&str>,
        rows: &[(String, f64, f64)],
        origin: f64,
    ) -> (f64, f64, Unmounted) {
        let (first, last) = (&rows[0], &rows[rows.len() - 1]);
        let mut extent = (first.1, last.2, (false, false));
        let Some(scroll) = self.virtual_scroll(scroll) else {
            return extent;
        };
        // The list's content and its child holding `row`: an item, between the spacers.
        let item = |row: &str| {
            let mut child = self.entries.key(row)?;
            loop {
                let parent = self.entries[child].parent?;
                if self.entries[parent].parent == Some(scroll) {
                    return Some((parent, child));
                }
                child = parent;
            }
        };
        if let Some((content, item)) = item(&first.0)
            && let Some(&spacer) = self.entries[content].children.first()
            && spacer != item
        {
            let rect = self.entries[spacer].rect;
            extent.0 = rect.y0 - origin;
            extent.2.0 = rect.height() >= 0.5;
        }
        if let Some((content, item)) = item(&last.0)
            && let Some(&spacer) = self.entries[content].children.last()
            && spacer != item
        {
            let rect = self.entries[spacer].rect;
            extent.1 = rect.y1 - origin;
            extent.2.1 = rect.height() >= 0.5;
        }
        extent
    }
    /// The row of `rows` (in order, with their top and bottom) `target` names, if mounted;
    /// `settled`: the list has rendered where the key scrolled it, so a place outside the rows
    /// goes to the nearest one.
    fn roving_target(
        rows: &[(String, f64, f64)],
        target: &RovingTarget,
        settled: bool,
    ) -> Option<String> {
        match target {
            &RovingTarget::Edge(last) => {
                if last { rows.last() } else { rows.first() }.map(|row| row.0.clone())
            }
            RovingTarget::Beside(from, after) => {
                let index = rows.iter().position(|row| &row.0 == from)?;
                let index = if *after {
                    index + 1
                } else {
                    index.checked_sub(1)?
                };
                rows.get(index).map(|row| row.0.clone())
            }
            &RovingTarget::At(y) => {
                if !settled && (y < rows.first()?.1 || y > rows.last()?.2) {
                    return None;
                }
                let distance = |row: &(String, f64, f64)| (row.1 - y).max(y - row.2).max(0.0);
                rows.iter()
                    .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                    .map(|row| row.0.clone())
            }
        }
    }
    /// Up/Down/Home/End/PageUp/PageDown on a row of a vertical grid: the row beside it, the first
    /// or last, the one a page of its scroll area on. A virtual list mounts only the rows near its
    /// viewport: one it has not mounted is scrolled to, and takes focus when the update that
    /// mounts it is laid out (`resolve_pending_roving`). With Shift (a multiselectable
    /// collection's, `multiselect_key`) the row it lands on gets the key too.
    fn rove_grid(&mut self, id: &str, group: &str, key: &str) -> Vec<Event> {
        let extend = key.starts_with("Shift").then(|| key.to_string());
        let key = key.strip_prefix("Shift").unwrap_or(key);
        let mut scroll = None;
        let mut ancestor = self.entries[id].parent;
        while let Some(parent) = ancestor {
            let entry = &self.entries[&parent];
            if entry.node.kind == "scroll" && entry.node.scroll_orientation != "horizontal" {
                scroll = Some(entry.node.id.clone());
                break;
            }
            ancestor = entry.parent;
        }
        let origin = scroll
            .as_deref()
            .map_or(0.0, |scroll| self.entries[scroll].rect.y0);
        let rows = self.roving_rows(group, origin);
        let Some(index) = rows.iter().position(|row| row.0 == id) else {
            return vec![];
        };
        let (top, bottom) = (rows[index].1, rows[index].2);
        let (start, end, (before, after)) = self.roving_extent(scroll.as_deref(), &rows, origin);
        let height = bottom - top;
        let page = scroll
            .as_deref()
            .map_or(f64::INFINITY, |scroll| self.entries[scroll].rect.height());
        // The target, and the span it takes in the rows a virtual list has not mounted.
        let (target, unmounted) = match key {
            "ArrowUp" => (
                RovingTarget::Beside(id.to_string(), false),
                before.then(|| ((top - height).max(start), top)),
            ),
            "ArrowDown" => (
                RovingTarget::Beside(id.to_string(), true),
                after.then(|| (bottom, (bottom + height).min(end))),
            ),
            "Home" => (
                RovingTarget::Edge(false),
                before.then_some((start, start + height)),
            ),
            "End" => (
                RovingTarget::Edge(true),
                after.then_some((end - height, end)),
            ),
            _ => {
                let page = if key == "PageUp" { -page } else { page };
                let near = (top + page).min(end - height).max(start);
                (
                    RovingTarget::At(near + height / 2.0),
                    Some((near, near + height)),
                )
            }
        };
        // The first or last mounted row is the grid's only when no row is unmounted past it.
        let edge_unmounted = matches!(target, RovingTarget::Edge(_)) && unmounted.is_some();
        if !edge_unmounted && let Some(target) = Self::roving_target(&rows, &target, false) {
            if target == id {
                return vec![];
            }
            let mut events: Vec<Event> = self
                .focus(&target)
                .map(|blurred| Event::Blur(Target::new(blurred)))
                .into_iter()
                .collect();
            if let Some(key) = extend {
                events.push(Event::Key(Key::new(target, key)));
            }
            return events;
        }
        let (Some(scroll), Some((from, to))) = (scroll, unmounted) else {
            return vec![];
        };
        let events = self.scroll_rows_into_view(&scroll, from, to);
        self.pending_roving = Some(PendingRoving {
            group: group.to_string(),
            offset: self.entries[&scroll].scroll,
            scroll,
            target,
            extend,
        });
        events
    }
    /// Scrolls `scroll` the least that shows content `from`..`to`.
    fn scroll_rows_into_view(&mut self, scroll: &str, from: f64, to: f64) -> Vec<Event> {
        let entry = &self.entries[scroll];
        let offset = from.min(entry.scroll).max(to - entry.rect.height());
        self.scroll_to(scroll, offset)
    }
    /// Focuses the grid row a key went to once the virtual list has rendered at the offset the
    /// key scrolled it to (its `virtualList` control value), however many unrelated updates
    /// come first; drops it when the list went or was scrolled elsewhere. A first or last row
    /// still past rows the list estimated scrolls on to the edge.
    fn resolve_pending_roving(&mut self) {
        let Some(pending) = self.pending_roving.as_ref() else {
            return;
        };
        let Some(entry) = self.entries.get(&pending.scroll) else {
            self.pending_roving = None;
            return;
        };
        if (entry.scroll - pending.offset).abs() >= 0.5 {
            self.pending_roving = None;
            return;
        }
        let rendered = entry
            .node
            .extra()
            .control
            .as_ref()
            .filter(|control| control.role == "virtualList")
            .map(|control| control.value);
        if rendered.is_some_and(|value| (value - pending.offset).abs() >= 0.5) {
            return;
        }
        let origin = entry.rect.y0;
        let Some(pending) = self.pending_roving.take() else {
            return;
        };
        let rows = self.roving_rows(&pending.group, origin);
        if let RovingTarget::Edge(last) = pending.target
            && let Some(edge) = if last { rows.last() } else { rows.first() }
        {
            let (start, end, (before, after)) =
                self.roving_extent(Some(&pending.scroll), &rows, origin);
            let height = edge.2 - edge.1;
            if if last { after } else { before } {
                let (from, to) = if last {
                    (end - height, end)
                } else {
                    (start, start + height)
                };
                let scrolled = self.entries[&pending.scroll].scroll;
                let events = self.scroll_rows_into_view(&pending.scroll, from, to);
                let offset = self.entries[&pending.scroll].scroll;
                // An edge the list cannot scroll further towards takes the mounted row.
                if (offset - scrolled).abs() >= 0.5 {
                    self.pending_layout_events.extend(events);
                    self.pending_roving = Some(PendingRoving { offset, ..pending });
                    return;
                }
            }
        }
        let Some(target) = Self::roving_target(&rows, &pending.target, true) else {
            return;
        };
        let queued = self.pending_interaction_events.len();
        let blurred = self.focus(&target);
        // No input follows to carry them: they go with the layout's.
        let mut events: Vec<Event> = blurred
            .map(|blurred| Event::Blur(Target::new(blurred)))
            .into_iter()
            .collect();
        events.extend(self.pending_interaction_events.split_off(queued));
        if let Some(key) = pending.extend {
            events.push(Event::Key(Key::new(target, key)));
        }
        self.pending_layout_events.extend(events);
    }
    fn focus_order(&self) -> Vec<String> {
        let modal = self.active_modal();
        let mut group_choice = HashMap::<String, String>::default();
        for &key in self.order() {
            let id = self.entries.id(key);
            if !self.takes_focus_in(id, modal) || self.is_virtual_parked(id) {
                continue;
            }
            if let Some(group) = self.roving_group(id) {
                let choice = group_choice
                    .entry(group.to_string())
                    .or_insert_with(|| id.to_string());
                let chosen =
                    self.entries[key]
                        .node
                        .extra()
                        .control
                        .as_ref()
                        .is_some_and(|control| {
                            control.selected == Some(true) || control.checked == Some(true)
                        });
                if chosen {
                    *choice = id.to_string();
                }
            }
        }
        if let Some(id) = &self.focused
            && let Some(group) = self.roving_group(id)
            && group_choice.contains_key(group)
        {
            group_choice.insert(group.to_string(), id.clone());
        }
        self.order()
            .iter()
            .map(|&key| self.entries.id(key))
            .filter(|&id| {
                self.takes_focus_in(id, modal)
                    && !self.is_virtual_parked(id)
                    && self
                        .roving_group(id)
                        .is_none_or(|group| group_choice.get(group).map(String::as_str) == Some(id))
            })
            .map(str::to_string)
            .collect()
    }
    /// `navigateFocus`: each action presses the key it stands for, a direction as `key_toward`
    /// takes its arrow: an open menu or Select takes it as the key; a control only along its own
    /// axis and up to its end; a group (radios, tabs, a date grid, a tree, a navigation menu) to
    /// its nearest member that way, without wrapping; a tree item only to open or close; the app
    /// never as a key event; and what nothing takes moves focus that way, or scrolls the area
    /// that shows nothing that way yet, resting on a scroll area that shows no control
    /// (`move_focus_toward`).
    pub fn navigate_focus(&mut self, action: crate::protocol::FocusNavigation) -> Vec<Event> {
        use crate::protocol::FocusNavigation::{
            Activate, Cancel, Down, Left, Next, Previous, Right, Up,
        };
        match action {
            Next => self.key("Tab"),
            Previous => self.key("ShiftTab"),
            Activate => self.key("Enter"),
            Cancel => self.escape(),
            Up => self.key_toward("ArrowUp", Some(action)),
            Down => self.key_toward("ArrowDown", Some(action)),
            Left => self.key_toward("ArrowLeft", Some(action)),
            Right => self.key_toward("ArrowRight", Some(action)),
        }
    }
    /// An arrow of `navigateFocus` nothing took: focus moves to what lies nearest that way
    /// (`nearest_toward`) of the candidates of `scan` (`FocusScan::candidates`, found here when
    /// the caller found none), from the focused node, or from the window's corner the move
    /// starts at when none has focus (`corner`). As in an Android ScrollView, a focused scroll
    /// area gives focus to what it shows that way from its own corner first, and the nearest
    /// scroll area around the focused node that can still move that way keeps the move to the
    /// nodes it shows: while none of them lies that way, it scrolls on as that arrow key scrolls
    /// it, so a far node takes focus only once it has come into view, and the area takes focus
    /// once the focused node is out of it.
    fn move_focus_toward(
        &mut self,
        direction: crate::protocol::FocusNavigation,
        scan: Option<FocusScan>,
    ) -> Vec<Event> {
        use crate::protocol::FocusNavigation::{Down, Left, Right, Up};
        let (key, horizontal, way) = match direction {
            Left => ("ArrowLeft", true, -1.0),
            Right => ("ArrowRight", true, 1.0),
            Up => ("ArrowUp", false, -1.0),
            Down => ("ArrowDown", false, 1.0),
            _ => return vec![],
        };
        let how = FocusHow {
            visible: true,
            scroll: true,
            select_all: true,
        };
        let scan = scan.unwrap_or_else(|| self.focus_scan());
        let focused = self
            .focused
            .clone()
            .and_then(|id| Some((self.visible_rect(&id)?, id)));
        let candidates = scan.candidates();
        let all = candidates.iter().map(|&(key, _, rect)| (key, rect));
        let target = match focused {
            None => nearest_toward(
                corner(self.entries[&self.root].rect, direction),
                all,
                direction,
            ),
            Some((rect, focused)) => {
                // A focused scroll area first yields focus to what it shows that way.
                let own = (self.entries[&focused].node.kind == "scroll")
                    .then(|| scan.around(self.entries.key(&focused)?))
                    .flatten()
                    .and_then(|own| {
                        let view = own.shown?;
                        nearest_in(&candidates, own, view, corner(view, direction), direction)
                    });
                let area = self
                    .key_scroller(&focused, horizontal, way)
                    .and_then(|area| {
                        let around = scan.around(self.entries.key(&area)?)?;
                        Some((around, around.shown?, area))
                    });
                match (own, area) {
                    (Some(key), _) => Some(key),
                    (None, Some((around, view, area))) => {
                        let found = (area != focused)
                            .then(|| nearest_in(&candidates, around, view, rect, direction))
                            .flatten();
                        match found {
                            Some(key) => Some(key),
                            None => {
                                let mut events = self.scroll_for_key(Some(&focused), key);
                                if area != focused
                                    && self.entries[&area].node.kind == "scroll"
                                    && !self.shows_once_scrolled(&focused, &area, view)
                                {
                                    self.focus_stop = Some(area.clone());
                                    let blurred = self.focus_by(&area, how);
                                    events.extend(self.blur_events(blurred));
                                }
                                return events;
                            }
                        }
                    }
                    (None, None) => nearest_toward(rect, all, direction),
                }
            }
        };
        let Some(target) = target.map(|key| self.entries.id(key).to_string()) else {
            return vec![];
        };
        if !self.takes_focus(&target) {
            self.focus_stop = Some(target.clone());
        }
        let blurred = self.focus_by(&target, how);
        self.blur_events(blurred)
    }
    /// `FocusScan`, in one walk down the tree in document order: what shows of each node (its
    /// box less the scroll around it, cut by the window, or the area its portal layer shows in,
    /// and by the scroll areas and boxes clipping overflow around it) and whether it is enabled,
    /// shown, in the active modal and parked by a virtual list come from what its parent passes
    /// down, where `ancestor_scroll_offset`, `enabled_chain` and `is_virtual_parked` walk up
    /// from one node.
    fn focus_scan(&self) -> FocusScan {
        #[derive(Clone, Copy)]
        struct Passed {
            /// How far its children show from where they are laid out, but for their own sticky
            /// and portal shifts (`ancestor_scroll_offset`).
            offset: Vec2,
            /// What of its layer the boxes clipping its children leave (`None`: nothing).
            clip: Option<BoxRect>,
            /// The same, but for the boxes holding the focused node.
            free: Option<BoxRect>,
            /// The window, or the area the portal layer it is in shows in.
            layer: BoxRect,
            enabled: bool,
            hidden: bool,
            in_modal: bool,
            parked: bool,
            /// Where in `chain` its child holding the focused node is, if it holds it.
            chain: Option<usize>,
        }
        enum Step {
            Open(NodeKey, Passed),
            /// The end of area `.0`'s subtree, `.1` shown nodes taking focus counted before it.
            AreaEnd(usize, usize),
            /// The end of the subtree of `around[.0]`.
            AroundEnd(usize),
        }
        let focused = self.focused.as_deref().and_then(|id| self.entries.key(id));
        let mut chain = Vec::new();
        let mut holder = focused;
        while let Some(key) = holder {
            chain.push(key);
            holder = self.entries[key].parent;
        }
        chain.reverse();
        let modal = self
            .active_modal()
            .and_then(|modal| self.entries.key(modal));
        let parked_rows: HashSet<NodeKey> = self
            .index
            .virtual_lists
            .iter()
            .filter_map(|list| self.virtual_parked_row_key(self.entries.key(list)?))
            .collect();
        let window = self.entries[&self.root].rect;
        let mut scan = FocusScan {
            focused,
            focused_group: self
                .focused
                .as_deref()
                .and_then(|id| self.roving_group(id))
                .and_then(|group| self.entries.key(group)),
            takers: Vec::new(),
            areas: Vec::new(),
            around: Vec::new(),
        };
        let mut shown_takers = 0;
        let mut at = 0;
        let mut stack: Vec<Step> = self
            .entries
            .key(&self.root)
            .map(|root| {
                Step::Open(
                    root,
                    Passed {
                        offset: Vec2::ZERO,
                        clip: Some(window),
                        free: Some(window),
                        layer: window,
                        enabled: true,
                        hidden: false,
                        in_modal: modal.is_none(),
                        parked: false,
                        chain: Some(0),
                    },
                )
            })
            .into_iter()
            .collect();
        while let Some(step) = stack.pop() {
            let (key, passed) = match step {
                Step::Open(key, passed) => (key, passed),
                Step::AreaEnd(area, before) => {
                    scan.areas[area].holds = shown_takers > before;
                    continue;
                }
                Step::AroundEnd(around) => {
                    scan.around[around].end = at;
                    continue;
                }
            };
            let Some(entry) = self.entries.get(key) else {
                continue;
            };
            let node = &entry.node;
            let place = at;
            at += 1;
            let enabled = passed.enabled
                && !node.disabled
                && !node.inert
                && node.string(StyleKey::Display, "flex") != "none";
            let hidden = self.own_hidden(entry).unwrap_or(passed.hidden);
            let in_modal = passed.in_modal || Some(key) == modal;
            let parked = passed.parked || (!parked_rows.is_empty() && parked_rows.contains(&key));
            let around = passed.chain.filter(|&index| chain.get(index) == Some(&key));
            let mut offset = passed.offset - self.sticky_shift(key);
            let (mut clip, mut free, mut layer) = (passed.clip, passed.free, passed.layer);
            if node.portal {
                offset -= self.position_try_shift(&node.id);
                if self.is_portal_root(&node.id) {
                    layer = self.portal_clip(&node.id, window);
                }
                (clip, free) = (Some(layer), Some(layer));
            }
            let visible = entry.rect - offset;
            let shown = clip.and_then(|clip| clip_shown(visible, clip));
            let shown_free = free.and_then(|free| clip_shown(visible, free));
            let usable = enabled && !hidden && in_modal && !parked;
            if usable && node.takes_focus() {
                shown_takers += usize::from(shown.is_some());
                scan.takers.push(Taker {
                    key,
                    at: place,
                    group: self
                        .roving_group(&node.id)
                        .and_then(|group| self.entries.key(group)),
                    chosen: node.extra().control.as_ref().is_some_and(|control| {
                        control.selected == Some(true) || control.checked == Some(true)
                    }),
                    shown: shown_free,
                });
            } else if usable
                && around.is_none()
                && node.kind == "scroll"
                && let Some(rect) = shown_free
            {
                let (along_x, along_y) = wheel::axes(node);
                if (along_x && entry.scroll_max_x > 0.0) || (along_y && entry.scroll_max > 0.0) {
                    stack.push(Step::AreaEnd(scan.areas.len(), shown_takers));
                    scan.areas.push(Area {
                        key,
                        at: place,
                        rect,
                        holds: false,
                    });
                }
            }
            if around.is_some() {
                stack.push(Step::AroundEnd(scan.around.len()));
                scan.around.push(Around {
                    key,
                    at: place,
                    end: place,
                    shown,
                });
            }
            // Nothing in a disabled, inert or undisplayed box takes focus or rests it.
            if !enabled && around.is_none() {
                continue;
            }
            let clips = clips_overflow(node);
            let passed = Passed {
                offset: offset + Vec2::new(entry.scroll_x, entry.scroll),
                clip: if clips { shown } else { clip },
                free: if around.is_some() {
                    Some(layer)
                } else if clips {
                    shown_free
                } else {
                    free
                },
                layer,
                enabled,
                hidden,
                in_modal,
                parked,
                chain: around.map(|index| index + 1),
            };
            stack.extend(
                entry
                    .children
                    .iter()
                    .rev()
                    .map(|&child| Step::Open(child, passed)),
            );
        }
        scan
    }
    /// Whether `id` is the scroll area `navigateFocus` rests focus on (`focus_stop`).
    pub(crate) fn is_focus_stop(&self, id: &str) -> bool {
        self.focus_stop.as_deref() == Some(id) && self.focused.as_deref() == Some(id)
    }
    /// Whether some of `id` shows in `view`, what scroll area `area` shows, once the area's
    /// scroll has eased to where it is headed.
    fn shows_once_scrolled(&self, id: &str, area: &str, view: BoxRect) -> bool {
        let entry = &self.entries[area];
        let ahead = self.wheel_target(area, entry.scroll) - entry.scroll;
        self.visible_rect(id)
            .and_then(|rect| clip_shown(rect - Vec2::new(0.0, ahead), view))
            .is_some()
    }
    /// Whether `id` is an item of a vertical menu (a dropdown's or a menu bar's open menu).
    fn in_vertical_menu(&self, id: &str) -> bool {
        self.entries
            .get(id)
            .and_then(|entry| entry.node.extra().control.as_ref())
            .is_some_and(|control| control.role == "menuitem")
            && self
                .roving_group(id)
                .and_then(|group| self.entries.get(group))
                .and_then(|entry| entry.node.extra().control.as_ref())
                .is_some_and(|group| group.orientation != "horizontal")
    }
    /// Whether focused `id` is an open popup's: a Select showing its list, or an open menu's
    /// item. `navigateFocus`'s directions go to it as its arrow keys do.
    fn in_open_popup(&self, id: &str) -> bool {
        self.in_vertical_menu(id)
            || self
                .entries
                .get(id)
                .and_then(|entry| entry.node.extra().control.as_ref())
                .is_some_and(|control| control.role == "select" && control.expanded == Some(true))
    }
    fn set_focus_visible(&mut self, visible: bool) {
        if self.focus_visible != visible {
            self.focus_visible = visible;
            if self.focused.is_some() {
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
        }
    }

    fn focus_with_visibility(&mut self, id: &str, visible: bool) -> Option<String> {
        self.focus_by(
            id,
            FocusHow {
                visible,
                scroll: true,
                select_all: false,
            },
        )
    }

    fn focus_by(&mut self, id: &str, how: FocusHow) -> Option<String> {
        self.vertical_goal = None;
        self.pending_roving = None;
        let stop = self.focus_stop.as_deref() == Some(id);
        if !stop && !self.takes_focus(id) {
            return None;
        }
        if !stop {
            self.focus_stop = None;
        }
        self.set_focus_visible(how.visible);
        let mut blurred = None;
        if self.focused.as_deref() != Some(id) {
            let ended = self.ime_finish();
            self.ime_ended.extend(ended);
            self.remember_left_field();
            // Text goes into a field now: a type-ahead string ends (a grid's edit started).
            if matches!(self.entries[id].node.kind.as_str(), "input" | "textarea") {
                self.left_field = None;
                self.type_ahead = None;
            }
            blurred = self.focused.replace(id.to_string());
            // The subtrees focus left and came into hear it before the node that took it (the
            // caller sends the blur first).
            self.sync_focus_within();
            self.pending_interaction_events
                .push(Event::Focus(Target::new(id)));
            self.selection_anchor = None;
            self.text_dragging = false;
            self.static_selection = None;
            self.static_text_dragging = false;
            let entry = &self.entries[id];
            self.caret = entry.node.extra().value.as_deref().map_or(0, str::len);
            // A single-line field only, as browsers do: a text area keeps its caret at the end.
            if how.select_all
                && self.caret > 0
                && entry.node.kind == NodeKind::Input
                && self.user_select_mode(id) != UserSelectMode::None
            {
                self.selection_anchor = Some(0);
            }
            self.dirty.paint = true;
            self.dirty.full_paint = true;
            self.touch_caret();
        }
        let mut virtual_scrolls = Vec::new();
        // Revealed from its box: one a layout left out lays out first.
        if let Err(message) = self.finish_deferred_holding(id) {
            self.warnings.push(message);
        }
        let ring = if how.scroll {
            self.focus_ring_margin(id)
        } else {
            0.0
        };
        let mut ancestor = self.entries[id].parent.filter(|_| how.scroll);
        while let Some(parent_id) = ancestor {
            if self.entries[&parent_id].node.kind == "scroll"
                && let (Some(target), Some(viewport)) = (
                    self.visible_rect(id).map(|rect| rect.inflate(ring, ring)),
                    self.visible_rect(self.entries.id(parent_id)),
                )
            {
                let viewport = if self.index.sticky.is_empty() {
                    viewport
                } else {
                    self.sticky_free_view(parent_id, id, viewport)
                };
                let delta_x = if target.x0 < viewport.x0 {
                    target.x0 - viewport.x0
                } else if target.x1 > viewport.x1 {
                    target.x1 - viewport.x1
                } else {
                    0.0
                };
                let delta_y = if target.y0 < viewport.y0 {
                    target.y0 - viewport.y0
                } else if target.y1 > viewport.y1 {
                    target.y1 - viewport.y1
                } else {
                    0.0
                };
                let entry = self.entries.get_mut(parent_id).unwrap();
                let next_x = (entry.scroll_x + delta_x).clamp(0.0, entry.scroll_max_x);
                let next_y = (entry.scroll + delta_y).clamp(0.0, entry.scroll_max);
                if next_x != entry.scroll_x || next_y != entry.scroll {
                    let variable_list = entry.node.extra().virtual_list.is_some();
                    let follows_tail = entry
                        .node
                        .extra()
                        .virtual_list
                        .as_ref()
                        .is_some_and(|metadata| metadata.follow_tail);
                    entry.scroll_x = next_x;
                    entry.scroll = next_y;
                    if variable_list {
                        let following_tail =
                            follows_tail && (next_y - entry.scroll_max).abs() <= 0.5;
                        entry.rare_mut().virtual_following_tail = following_tail;
                    }
                    self.dirty.paint = true;
                    self.dirty.full_paint = true;
                    self.hover_after_scroll = true;
                    if variable_list {
                        virtual_scrolls.push(parent_id);
                    }
                }
            }
            ancestor = self.entries[&parent_id].parent;
        }
        for list_key in virtual_scrolls {
            let list_id = self.entries.id(list_key).to_string();
            self.refresh_virtual_anchor(&list_id);
        }
        self.sync_virtual_focus();
        blurred
    }

    pub fn focus(&mut self, id: &str) -> Option<String> {
        self.focus_with_visibility(id, true)
    }
    /// `focus`, scrolling nothing to show it with `prevent_scroll` (DOM `focus({ preventScroll })`).
    pub fn focus_with_scroll(&mut self, id: &str, prevent_scroll: bool) -> Option<String> {
        self.focus_by(
            id,
            FocusHow {
                visible: true,
                scroll: !prevent_scroll,
                select_all: false,
            },
        )
    }
    /// `modal_changed`: the update opened, closed or switched the active modal.
    fn prune_interaction(&mut self, modal_changed: bool) {
        self.edit_history.retain(|id, _| {
            self.entries
                .get(id)
                .is_some_and(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"))
        });
        self.edits.retain(|id, _| {
            self.entries
                .get(id)
                .is_some_and(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"))
        });
        let keep_hovered = self
            .hovered
            .as_deref()
            .is_some_and(|id| self.interactive(id));
        let modal = self.active_modal().map(str::to_string);
        let keep_focused = self.focused.as_deref().is_some_and(|id| {
            self.takes_focus_in(id, modal.as_deref())
                || (self.focus_stop.as_deref() == Some(id)
                    && self.enabled_chain(id)
                    && modal
                        .as_deref()
                        .is_none_or(|modal| self.is_descendant_of(id, modal)))
        });
        if !keep_focused {
            self.focus_stop = None;
        }
        let keep_pressed = self
            .pressed
            .as_deref()
            .is_some_and(|id| self.interactive(id));
        let keep_static_selection = self.static_selection.as_ref().is_none_or(|selection| {
            let selectable = |id: &str| {
                self.entries.contains_key(id) && self.user_select_mode(id) != UserSelectMode::None
            };
            match &selection.atomic_root {
                // A `userSelect: all` subtree is the whole selection, whatever the ends.
                Some(root) => selectable(root),
                None => selectable(&selection.anchor_id) && selectable(&selection.focus_id),
            }
        });
        let changed = (!keep_hovered && self.hovered.is_some())
            || (!keep_focused && self.focused.is_some())
            || (!keep_pressed && self.pressed.is_some());
        if !keep_hovered {
            self.hovered = None;
        }
        // A field or text client that turned read-only keeps focus, and what it shows of a
        // composition is committed there, as Firefox does when the IME state changes.
        let read_only_composing = self.focused.as_deref().is_some_and(|focused| {
            (self.ime_target() == Some(focused)
                && self
                    .entries
                    .get(focused)
                    .is_some_and(|entry| entry.node.read_only))
                || (self
                    .client_composition
                    .as_ref()
                    .is_some_and(|(client, _)| client == focused)
                    && self
                        .text_client(focused)
                        .is_some_and(|client| client.read_only))
        });
        if keep_focused && read_only_composing {
            let ended = self.ime_finish();
            self.ime_ended.extend(ended);
        }
        // A modal's first control takes focus when the modal opens or the focused node is gone,
        // not when focus was cleared on purpose inside it (a press on the panel, `app.blur()`).
        let lost = self.focused.is_some();
        if !keep_focused {
            // A node still there that can no longer hold focus (disabled, inert, hidden, outside
            // a modal) hears it go, after the commit of its composition and before what held it
            // hears focus leave (`sync_focus_within`); a node that went has no one to tell.
            let ended = self.ime_finish();
            self.ime_ended.extend(ended);
            if let Some(id) = self
                .focused
                .clone()
                .filter(|id| self.entries.contains_key(id.as_str()))
            {
                self.pending_interaction_events
                    .push(Event::Blur(Target::new(id)));
            }
            // Moving focus into a modal keeps the input modality: a mouse-opened
            // dialog must not paint a keyboard ring on its first control.
            let keyboard = self.focus_visible;
            // A removed one left its nearest remaining ancestor there (`remove_entries`).
            if let Some(id) = self
                .focused
                .take()
                .filter(|id| self.entries.contains_key(id))
            {
                self.last_focused = Some(id);
                self.focus_gone = false;
            }
            self.focus_visible = false;
            self.caret = 0;
            self.selection_anchor = None;
            self.text_dragging = false;
            if modal.is_some()
                && (lost || modal_changed)
                && let Some(id) = self.focus_order().into_iter().next()
            {
                let _ = self.focus_with_visibility(&id, keyboard);
            }
        }
        if !keep_pressed {
            self.pressed = None;
        }
        if self
            .focused
            .as_deref()
            .is_some_and(|id| self.user_select_mode(id) == UserSelectMode::None)
        {
            self.selection_anchor = None;
            self.text_dragging = false;
        }
        if !keep_static_selection {
            self.static_selection = None;
            self.static_text_dragging = false;
        }
        self.repoint_atomic_selection();
        if self
            .scroll_drag
            .as_ref()
            .is_some_and(|drag| !self.entries.contains_key(&drag.id))
        {
            self.scroll_drag = None;
        }
        if changed {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        // The update may have moved what a pressed node's group holds.
        self.refresh_press_groups();
        self.sync_virtual_focus();
        self.sync_focus_within();
        self.prune_edit_menu();
        self.prune_touch_select();
    }

    /// The last modal in document order that takes input: one disabled or inert, or held by
    /// such a node, traps nothing.
    pub(crate) fn active_modal(&self) -> Option<&str> {
        self.index
            .modals
            .iter()
            .filter(|id| self.entries.contains_key(*id) && !self.blocked(id))
            .max_by(|a, b| self.document_order(a, b))
            .map(String::as_str)
    }

    pub(crate) fn is_descendant_of(&self, id: &str, ancestor: &str) -> bool {
        let mut current = Some(id);
        while let Some(current_id) = current {
            if current_id == ancestor {
                return true;
            }
            current = self
                .entries
                .get(current_id)
                .and_then(|entry| self.entries.parent_of(entry));
        }
        false
    }
    pub(crate) fn user_select_mode(&self, id: &str) -> UserSelectMode {
        let Some(entry) = self.entries.get(id) else {
            return UserSelectMode::None;
        };
        if self.is_inert(entry.node.key) {
            return UserSelectMode::None;
        }
        match entry.node.string(StyleKey::UserSelect, "auto") {
            "none" => UserSelectMode::None,
            "all" => UserSelectMode::All,
            "text" => UserSelectMode::Text,
            _ => {
                let mut parent = self.entries.parent_of(entry);
                while let Some(parent_id) = parent {
                    let Some(parent_entry) = self.entries.get(parent_id) else {
                        break;
                    };
                    match parent_entry.node.string(StyleKey::UserSelect, "auto") {
                        "none" => return UserSelectMode::None,
                        "all" => return UserSelectMode::All,
                        "text" => return UserSelectMode::Text,
                        _ => parent = self.entries.parent_of(parent_entry),
                    }
                }
                if matches!(entry.node.kind.as_str(), "input" | "textarea") {
                    UserSelectMode::Text
                } else {
                    UserSelectMode::None
                }
            }
        }
    }
    fn user_select_all_root(&self, id: &str) -> Option<String> {
        let mut current = Some(id);
        let mut selected = None;
        while let Some(current_id) = current {
            let entry = self.entries.get(current_id)?;
            match entry.node.string(StyleKey::UserSelect, "auto") {
                "all" => selected = Some(current_id.to_string()),
                "none" | "text" => break,
                _ => {}
            }
            current = self.entries.parent_of(entry);
        }
        selected
    }
    pub(crate) fn visible_rect(&self, id: &str) -> Option<BoxRect> {
        Some(self.entries.get(id)?.rect - self.ancestor_scroll_offset(id))
    }
    fn set_slider(&mut self, id: &str, value: f64) -> Vec<Event> {
        if !value.is_finite() {
            return vec![];
        }
        let Some(entry) = self.entries.get_mut(id) else {
            return vec![];
        };
        // Read first: a node without a control keeps no extra box of its own.
        if entry.node.extra().control.is_none() {
            return vec![];
        }
        let control = entry
            .node
            .extra_mut()
            .control
            .as_mut()
            .expect("checked above");
        let steps = ((value - control.min) / control.step).round();
        let next = (control.min + steps * control.step).clamp(control.min, control.max);
        let tolerance = f64::EPSILON * next.abs().max(control.value.abs()).max(1.0);
        if (next - control.value).abs() <= tolerance {
            return vec![];
        }
        control.value = next;
        // Only the slider paints its value: the rest of the frame (glass cards around it,
        // a dashboard's other widgets) is reused while it is dragged.
        self.dirty.paint = true;
        self.mark_paint_changed(id);
        vec![Event::ValueChange(ValueChange {
            id: id.to_string(),
            value: next,
        })]
    }
    fn slider_from_pointer(&mut self, id: &str) -> Vec<Event> {
        let Some(rect) = self.visible_rect(id) else {
            return vec![];
        };
        let Some(control) = self
            .entries
            .get(id)
            .and_then(|entry| entry.node.extra().control.as_ref())
        else {
            return vec![];
        };
        let (min, max) = (control.min, control.max);
        let Some(ratio) = self.slider_ratio_at_pointer(id, rect) else {
            return vec![];
        };
        self.set_slider(id, min + (max - min) * ratio)
    }
    /// A press on a splitter takes hold of it where it is: it does not jump to the pointer.
    fn grab_splitter(&mut self, id: &str) {
        let Some(control) = self
            .entries
            .get(id)
            .and_then(|entry| entry.node.extra().control.as_ref())
        else {
            return;
        };
        let along = if control.orientation == "vertical" {
            self.mouse.1
        } else {
            self.mouse.0
        };
        self.splitter_grab = Some((along, control.value));
    }
    /// The splitter follows the pointer from where it was grabbed. Its value is the percent of
    /// the room its parent's content box leaves beside it that goes before it (`Resizable`'s
    /// panels share it as flex `value` and `100 - value`), so it moves as far as the pointer
    /// and, held past a limit, waits there until the pointer comes back to it.
    fn splitter_from_pointer(&mut self, id: &str) -> Vec<Event> {
        let Some((grab, start)) = self.splitter_grab else {
            return vec![];
        };
        let Some(entry) = self.entries.get(id) else {
            return vec![];
        };
        let Some(parent) = entry.parent.and_then(|parent| self.entries.get(parent)) else {
            return vec![];
        };
        let Some(control) = entry.node.extra().control.as_ref() else {
            return vec![];
        };
        let pad = parent.node.insets(StyleKey::Padding);
        let border = parent.node.insets(StyleKey::BorderWidth);
        let (pointer, span, handle, inset) = if control.orientation == "vertical" {
            (
                self.mouse.1,
                parent.rect.height(),
                entry.rect.height(),
                pad[0] + pad[2] + border[0] + border[2],
            )
        } else {
            (
                self.mouse.0,
                parent.rect.width(),
                entry.rect.width(),
                pad[1] + pad[3] + border[1] + border[3],
            )
        };
        let room = (span - f64::from(inset) - handle).max(1.0);
        // Right to left, what goes before it is on its right.
        let moved = if control.orientation != "vertical" && entry.node.rtl() {
            grab - pointer
        } else {
            pointer - grab
        };
        self.set_slider(id, start + moved / room * 100.0)
    }
    fn begin_static_text_selection(&mut self, id: &str) {
        match self.user_select_mode(id) {
            UserSelectMode::None => {
                self.static_selection = None;
                self.static_text_dragging = false;
            }
            UserSelectMode::All => {
                let root = self
                    .user_select_all_root(id)
                    .unwrap_or_else(|| id.to_string());
                self.static_selection = Some(StaticTextSelection {
                    anchor_id: id.to_string(),
                    anchor: 0,
                    focus_id: id.to_string(),
                    focus: self.entries[id].node.text.len(),
                    atomic_root: Some(root),
                });
                self.static_text_dragging = false;
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
            UserSelectMode::Text => {
                let Some(index) = self.static_text_index_from_pointer(id) else {
                    return;
                };
                self.static_selection = Some(StaticTextSelection {
                    anchor_id: id.to_string(),
                    anchor: index,
                    focus_id: id.to_string(),
                    focus: index,
                    atomic_root: None,
                });
                self.static_text_dragging = true;
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
        }
    }
    /// A kept `userSelect: all` selection whose end text went or can no longer be selected ends
    /// on its block's first and last selectable texts instead, as what reads its ends expects
    /// (the Menu key, inspect); it goes with the last of them.
    fn repoint_atomic_selection(&mut self) {
        let Some(selection) = self.static_selection.as_ref() else {
            return;
        };
        let Some(root) = selection.atomic_root.as_deref() else {
            return;
        };
        let selectable = |id: &str| {
            self.entries.get(id).is_some_and(|entry| {
                matches!(
                    entry.node.kind.as_str(),
                    "text" | "markdown" | "code" | "diff"
                )
            }) && self.user_select_mode(id) != UserSelectMode::None
        };
        if selectable(&selection.anchor_id) && selectable(&selection.focus_id) {
            return;
        }
        let mut texts = self
            .order()
            .iter()
            .map(|&key| self.entries.id(key))
            .filter(|id| (*id == root || self.is_descendant_of(id, root)) && selectable(id));
        let first = texts.next().map(str::to_string);
        let last = texts.last().map(str::to_string).or_else(|| first.clone());
        match (first, last) {
            (Some(first), Some(last)) => {
                let focus = self.entries[last.as_str()].node.text.len();
                let selection = self.static_selection.as_mut().expect("checked above");
                selection.anchor_id = first;
                selection.anchor = 0;
                selection.focus_id = last;
                selection.focus = focus;
            }
            _ => {
                self.static_selection = None;
                self.static_text_dragging = false;
            }
        }
    }
    fn update_static_text_selection_from_pointer(&mut self) {
        if !self.static_text_dragging {
            return;
        }
        let Some(id) = self.selectable_text_hit_root() else {
            return;
        };
        match self.user_select_mode(&id) {
            UserSelectMode::None => {}
            UserSelectMode::All => {
                let root = self.user_select_all_root(&id).unwrap_or_else(|| id.clone());
                if let Some(selection) = self.static_selection.as_mut() {
                    selection.focus_id = id.clone();
                    selection.focus = self.entries[&id].node.text.len();
                    selection.atomic_root = Some(root);
                }
                self.static_text_dragging = false;
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
            UserSelectMode::Text => {
                let Some((index, under)) = self.static_text_hit_from_pointer(&id) else {
                    return;
                };
                if let Some(selection) = self.static_selection.as_mut() {
                    selection.focus_id = id;
                    selection.focus = index;
                    selection.atomic_root = None;
                    self.dirty.paint = true;
                    self.dirty.full_paint = true;
                    self.extend_static_unit(under);
                }
            }
        }
    }
    fn drop_target_enabled(&self, id: &str, source: &str) -> bool {
        if !self
            .entries
            .get(id)
            .is_some_and(|entry| entry.node.drop_target)
        {
            return false;
        }
        let mut current = Some(id);
        while let Some(current_id) = current {
            if current_id == source {
                return false;
            }
            let Some(entry) = self.entries.get(current_id) else {
                return false;
            };
            if entry.node.disabled
                || entry.node.inert
                || entry.node.string(StyleKey::Display, "flex") == "none"
            {
                return false;
            }
            current = self.entries.parent_of(entry);
        }
        true
    }
    /// The drop target under the pointer for a drag of `source`, which is not its own target.
    fn drop_target_at_pointer(&self, source: &str) -> Option<String> {
        self.drop_target_at(self.mouse, self.entries.key(source), |id| {
            self.drop_target_enabled(id, source)
        })
    }
    /// The drop target a drag at `point` is over, as browsers find it: the innermost node
    /// `accepts` among the topmost element there and those holding it in its layer (`skip`'s
    /// subtree seen through). None when that element is no target's, or behind the open modal.
    fn drop_target_at(
        &self,
        point: (f64, f64),
        skip: Option<NodeKey>,
        accepts: impl Fn(&str) -> bool,
    ) -> Option<String> {
        let modal = self.active_modal();
        self.hit_path_at(point, skip)
            .into_iter()
            .rev()
            .map(|(id, _)| id)
            .find(|id| accepts(id) && modal.is_none_or(|modal| self.is_descendant_of(id, modal)))
    }
    /// How far (logical px) a press may travel and still click rather than drag.
    #[cfg(any(target_os = "windows", test))]
    pub fn set_drag_threshold(&mut self, threshold: f64) {
        self.drag_threshold = threshold;
    }
    fn pointer_drag_move(&mut self) -> Option<Vec<Event>> {
        let drag = self.pointer_drag.as_ref()?;
        if !self.entries.contains_key(&drag.id) {
            return Some(self.cancel_pointer_drag());
        }
        let (x, y) = self.mouse;
        let mut events = vec![];
        if !drag.active {
            let (origin_x, origin_y) = drag.origin;
            if (x - origin_x).hypot(y - origin_y) < self.drag_threshold {
                return None;
            }
            let id = drag.id.clone();
            if let Some(drag) = self.pointer_drag.as_mut() {
                drag.active = true;
            }
            self.text_dragging = false;
            self.static_text_dragging = false;
            self.static_selection = None;
            self.dirty.paint = true;
            self.dirty.full_paint = true;
            events.push(Event::DragStart(DragStart {
                id,
                x: origin_x,
                y: origin_y,
            }));
        }
        let id = self.pointer_drag.as_ref()?.id.clone();
        let over = self.drop_target_at_pointer(&id);
        events.push(Frequent::DragMove { id, x, y, over }.into());
        Some(events)
    }
    /// What the pointer rests on now: its hover styles, and `hover` events when that changed.
    fn hover_at_pointer(&mut self) -> Vec<Event> {
        self.hover_at_pointer_path().0
    }

    /// `hover_at_pointer`, with the hover path while it still holds (`refresh_hover_chain_path`).
    fn hover_at_pointer_path(&mut self) -> (Vec<Event>, Option<Vec<String>>) {
        let next = self.hit_root(false);
        let mut events = vec![];
        if next != self.hovered {
            if let Some(id) = &self.hovered {
                events.push(Event::Hover(Hover {
                    entered: false,
                    id: id.into(),
                    index: None,
                }));
            }
            if let Some(id) = &next {
                events.push(Event::Hover(Hover {
                    entered: true,
                    id: id.into(),
                    index: None,
                }));
            }
            let previous = self.hovered.take();
            self.invalidate_hover_paint(previous.as_slice(), next.as_slice());
            self.invalidate_group_active(previous.as_deref(), next.as_deref());
            self.hovered = next;
        }
        let path = self.refresh_hover_chain_path();
        (events, path)
    }
    pub fn pointer_move(&mut self, x: f64, y: f64) -> Vec<Event> {
        if self.popup_menu_pointer_move(x, y) || self.edit_menu_pointer_move(x, y) {
            return vec![];
        }
        self.pointer_dismisses_touch_select();
        if self.touch_handle_move(x, y) {
            return vec![];
        }
        // A mouse or touchpad moved: the next wheel event picks its area afresh.
        if self.mouse != (x, y) {
            self.wheel_latch = None;
        }
        self.mouse = (x, y);
        self.pointer_hovers = true;
        self.long_press_move(x, y);
        if self.text_dragging
            && let Some(id) = self.focused.clone()
            && matches!(self.entries[&id].node.kind.as_str(), "input" | "textarea")
            && self.user_select_mode(&id) == UserSelectMode::Text
        {
            if let Some(under) = self.place_text_caret_from_pointer(&id) {
                self.extend_field_unit(&id, under);
            }
            if self.entries[&id].node.kind == "textarea" {
                self.ensure_focused_textarea_caret_visible();
            }
        }
        self.update_static_text_selection_from_pointer();
        if let Some(drag) = &self.scroll_drag {
            let id = drag.id.clone();
            let axis = drag.axis;
            let grab = drag.grab;
            return self.drag_scrollbar(&id, axis, grab);
        }
        self.arm_auto_scroll();
        self.hover_after_scroll = false;
        let (mut events, path) = self.hover_at_pointer_path();
        events.extend(self.report_pointer_on(path));
        if let Some(drag_events) = self.pointer_drag_move() {
            events.extend(drag_events);
            self.arm_auto_scroll();
            return events;
        }
        if let Some(id) = self
            .pressed
            .clone()
            .filter(|id| matches!(self.entries[id].node.kind.as_str(), "slider" | "splitter"))
        {
            events.extend(if self.entries[&id].node.kind == "splitter" {
                self.splitter_from_pointer(&id)
            } else {
                self.slider_from_pointer(&id)
            });
        }
        events
    }
    /// `pointerMove` for every node under the pointer that asked for it (`onPointerMove`),
    /// innermost first, each in its own coordinates like DOM `offsetX`; `pointerLeave` once
    /// the pointer leaves a node's box, as DOM `pointerleave` does. A child with its own
    /// handler does not take the pointer from its ancestors: a control bar's button keeps
    /// the screen's auto-hide timer alive and does not "leave" the screen.
    fn report_pointer(&mut self) -> Vec<Event> {
        self.report_pointer_on(None)
    }

    /// `report_pointer` over `path` when it is the hover path already walked.
    fn report_pointer_on(&mut self, path: Option<Vec<String>>) -> Vec<Event> {
        if self
            .pointer_capture
            .as_ref()
            .is_some_and(|id| !self.entries.contains_key(id))
        {
            self.pointer_capture = None;
        }
        let targets: Vec<String> = if let Some(id) = &self.pointer_capture {
            vec![id.clone()]
        } else if self.index.pointer_reporters.is_empty() {
            Vec::new()
        } else {
            path.unwrap_or_else(|| self.hover_path())
                .into_iter()
                .rev()
                .filter(|id| {
                    self.entries
                        .get(id)
                        .is_some_and(|entry| entry.node.report_pointer)
                })
                .collect()
        };
        let mut events = vec![];
        let previous = std::mem::take(&mut self.last_pointer_report);
        for (id, ..) in &previous {
            if !targets.contains(id) {
                events.push(Event::PointerLeave(Target::new(id)));
            }
        }
        for id in targets {
            let (x, y) = self.pointer_in(&id);
            let report = (id.clone(), x, y);
            if !previous.contains(&report) {
                events.push(Frequent::PointerMove { id, x, y }.into());
            }
            self.last_pointer_report.push(report);
        }
        events
    }
    /// DOM `setPointerCapture` (`Some`) and `releasePointerCapture` (`None`): while a node holds
    /// it, pointer moves report to it alone, outside its box too, as a drag needs.
    pub fn capture_pointer(&mut self, id: Option<String>) -> Vec<Event> {
        self.pointer_capture = id.filter(|id| self.entries.contains_key(id));
        if self.mouse.0 < 0.0 {
            return vec![];
        }
        self.report_pointer()
    }
    /// The node holding pointer capture, if any.
    pub fn pointer_capture(&self) -> Option<&str> {
        self.pointer_capture.as_deref()
    }
    pub fn pointer_leave(&mut self) -> Vec<Event> {
        if self.pointer_capture.is_some() || self.press_dragging() {
            // A captured drag, or one its held press makes, keeps going outside the window
            // (where it auto-scrolls), as browsers do.
            return vec![];
        }
        let mut events = vec![];
        for (id, ..) in std::mem::take(&mut self.last_pointer_report) {
            events.push(Event::PointerLeave(Target::new(id)));
        }
        if self.mouse.0 >= 0.0 {
            self.pointer_left_at = self.mouse;
        }
        self.mouse = (-1.0, -1.0);
        self.refresh_hover_chain();
        if let Some(id) = self.hovered.take() {
            self.invalidate_hover_paint(std::slice::from_ref(&id), &[]);
            self.invalidate_group_active(Some(&id), None);
            events.push(Event::Hover(Hover {
                entered: false,
                id,
                index: None,
            }));
        }
        events
    }
    pub fn blur(&mut self) -> Option<String> {
        self.close_edit_menu();
        self.close_popup_menu();
        self.dismiss_touch_select();
        self.vertical_goal = None;
        self.scroll_drag = None;
        self.text_dragging = false;
        self.static_text_dragging = false;
        let ended = self.ime_finish();
        self.ime_ended.extend(ended);
        self.remember_left_field();
        self.focus_stop = None;
        let blurred = self.focused.take();
        if blurred.is_some() {
            self.last_focused.clone_from(&blurred);
        }
        self.focus_visible = false;
        if blurred.is_some() || self.pressed.take().is_some() {
            self.caret = 0;
            self.selection_anchor = None;
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        self.sync_virtual_focus();
        self.sync_focus_within();
        blurred
    }
    /// Focus is leaving a text field for another node or another window: it and its selection
    /// are kept for `restore_left_field`.
    fn remember_left_field(&mut self) {
        if self.text_field_focused()
            && let Some(id) = self.focused.clone()
        {
            self.left_field = Some((id, self.caret, self.selection_anchor));
        }
    }
    /// An Edit menu item chosen where its menu took the focus (a drawn menu bar, a tray menu
    /// that took the foreground): while no text field has focus, the field focus last left takes
    /// it back with the selection it had, if it can still take it. The events of the move.
    pub fn restore_left_field(&mut self) -> Vec<Event> {
        if self.text_field_focused() {
            return vec![];
        }
        let Some((id, caret, anchor)) = self.left_field.take() else {
            return vec![];
        };
        let field = self
            .entries
            .get(id.as_str())
            .is_some_and(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"));
        if !field || !self.takes_focus(&id) {
            return vec![];
        }
        let blurred = self.focus_by(
            &id,
            FocusHow {
                visible: false,
                scroll: false,
                select_all: false,
            },
        );
        let events = self.blur_events(blurred);
        if self.focused.as_deref() == Some(id.as_str()) {
            let entry = &self.entries[id.as_str()];
            let value = entry.node.extra().value.as_deref().unwrap_or("");
            let caret = floor_boundary(value, caret.min(value.len()));
            let anchor = anchor.map(|anchor| floor_boundary(value, anchor.min(value.len())));
            self.caret = caret;
            self.selection_anchor = anchor.filter(|&anchor| anchor != caret);
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        events
    }
    /// The events of focus leaving `blurred`: the commit of the composition the move ended
    /// (`ime_finish`), then its `blur`.
    pub(crate) fn blur_events(&mut self, blurred: Option<String>) -> Vec<Event> {
        let mut events = std::mem::take(&mut self.ime_ended);
        events.extend(blurred.map(|blurred| Event::Blur(Target::new(blurred))));
        events
    }
    /// Clears keyboard focus alone (DOM `blur()`, a press on something that cannot take focus):
    /// a press in progress keeps its click. The node that had it, if any.
    pub fn release_focus(&mut self) -> Option<String> {
        self.focused.as_ref()?;
        self.vertical_goal = None;
        self.text_dragging = false;
        let ended = self.ime_finish();
        self.ime_ended.extend(ended);
        self.focus_stop = None;
        let blurred = self.focused.take();
        self.left_field = None;
        self.prune_touch_select();
        self.last_focused.clone_from(&blurred);
        self.focus_visible = false;
        self.caret = 0;
        self.selection_anchor = None;
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        self.sync_virtual_focus();
        self.sync_focus_within();
        blurred
    }
    /// Where a press (on anything but a text field) sends keyboard focus, as a DOM `mousedown`
    /// does: walking up from the deepest pressed node, the first that takes focus, else nowhere.
    /// A drag region (a title bar) or a `keepFocus` node on the way leaves it where it is.
    /// Hit testing passes through what is no control, so the pressed node (`hovered`) may lie
    /// under the deepest node at the pointer rather than around it: a focusable surface over a
    /// sibling Pressable, a decoration over a toolbar. Then the deepest node's own branch, up
    /// to the ancestor it shares with the pressed node, decides first, then the pressed node's.
    /// On that branch only nodes whose own rect holds the pointer decide (not the Pressable an
    /// overflowing badge belongs to), and it ends at its layer's portal root (a pass-through
    /// tooltip lane does not hand the press to its owner's row).
    fn press_focus(&self, hovered: Option<&str>) -> PressFocus {
        let modal = self.active_modal();
        let decide = |id: &str| {
            let entry = self.entries.get(id)?;
            if entry.node.keep_focus || entry.node.drag_region {
                Some(PressFocus::Keep)
            } else if self.takes_focus_in(id, modal) {
                Some(PressFocus::Focus(id.to_string()))
            } else {
                None
            }
        };
        let parent = |id: &str| {
            self.entries
                .get(id)
                .and_then(|entry| self.entries.parent_id(entry))
        };
        let path = self.hover_path_marked();
        let mut current = path.last().map(|(id, _)| id.clone());
        if let Some(hovered) = hovered {
            let mut shared = vec![hovered.to_string()];
            while let Some(next) = parent(shared.last().expect("starts with hovered")) {
                shared.push(next);
            }
            for (id, under) in path.iter().rev() {
                if shared.contains(id) {
                    break;
                }
                if let Some(answer) = under.then(|| decide(id)).flatten() {
                    return answer;
                }
            }
            current = Some(hovered.to_string());
        }
        while let Some(id) = current {
            if let Some(answer) = decide(&id) {
                return answer;
            }
            current = parent(&id);
        }
        PressFocus::Release
    }
    /// Escape: Tarve's own use of it (cancelling a drag, closing a select), else an `escape`
    /// event for the app, naming the focused node (`target`) so that a focused field's own
    /// `onEscape` takes it before the topmost overlay's.
    pub fn escape(&mut self) -> Vec<Event> {
        if self.popup_menu_key("Escape") || self.close_edit_menu() {
            return vec![];
        }
        let handled = self.key("Escape");
        if handled.is_empty() {
            vec![Event::Escape(Escape {
                target: self.focused.clone(),
            })]
        } else {
            handled
        }
    }
    /// A primary press at the pointer: counted (`click_count`), `pointerDown` for the nodes
    /// that take it, then what the press does.
    pub fn pointer_down(&mut self) -> Vec<Event> {
        if self.popup_menu_press(0) || self.edit_menu_press(0) {
            self.press.long_touch = false;
            return vec![];
        }
        self.pointer_dismisses_touch_select();
        if self.touch_select_press() {
            return vec![];
        }
        self.type_ahead = None;
        self.press.unit = None;
        self.focus_gone = false;
        let target = self.hit_root(false);
        // A press inside the text client the IME composes in commits the composition where it
        // shows before the app moves its caret (as a browser does).
        let inside_composition = self
            .client_composition
            .as_ref()
            .is_some_and(|(client, _)| self.hover_path().contains(client));
        let mut events = if inside_composition {
            self.ime_finish()
        } else {
            vec![]
        };
        events.extend(self.report_press_down(0, target.clone()));
        events.extend(self.press_primary(target));
        if self.pointer_is_touch() {
            self.touch_pressed();
        }
        events
    }
    /// The primary press on `target`, the node under the pointer (`hit_root`).
    fn press_primary(&mut self, target: Option<String>) -> Vec<Event> {
        self.vertical_goal = None;
        self.pending_roving = None;
        self.pointer_drag = None;
        self.splitter_grab = None;
        self.active_linger = None;
        self.pressed_link = None;
        self.pressed_diff_row = None;
        self.set_focus_visible(false);
        if let Some(id) = self.outside_dismissal_at_pointer() {
            self.pressed = None;
            self.text_dragging = false;
            self.static_text_dragging = false;
            return vec![Event::Outside(Target::new(id))];
        }
        if let Some((id, axis, grab)) = self.scrollbar_at_pointer() {
            self.pressed = None;
            self.scroll_drag = Some(ScrollDrag {
                id: id.clone(),
                axis,
                grab,
            });
            return self.drag_scrollbar(&id, axis, grab);
        }
        let selectable_text = self.selectable_text_hit_root();
        if let Some(id) = selectable_text.as_deref()
            && let Some(href) = self.markdown_link_at_pointer(id)
        {
            self.pressed_link = Some((id.to_string(), href));
        } else if let Some(run) = self.text_run_at_pointer() {
            self.pressed_link = Some(run);
        }
        if let Some(id) = selectable_text.as_deref()
            && self
                .entries
                .get(id)
                .is_some_and(|entry| entry.node.kind == "diff")
            && let Some(index) = self.diff_row_index_at_pointer(id)
        {
            self.pressed_diff_row = Some((id.to_string(), index));
        }
        self.hovered = target;
        self.refresh_hover_chain();
        self.pressed = self.hovered.clone();
        self.refresh_press_groups();
        self.pointer_drag = self
            .pressed
            .as_deref()
            .filter(|id| self.entries[*id].node.draggable && self.interactive(id))
            .map(|id| PointerDrag {
                id: id.to_string(),
                origin: self.mouse,
                active: false,
            });
        self.long_press_down();
        let mut events = vec![];
        let hovered_field = self
            .hovered
            .as_deref()
            .is_some_and(|id| matches!(self.entries[id].node.kind.as_str(), "input" | "textarea"));
        if let Some(id) = self.hovered.clone().filter(|_| hovered_field) {
            let focusing = self.focused.as_deref() != Some(id.as_str());
            let blurred = self.focus_with_visibility(&id, false);
            events.extend(self.blur_events(blurred));
            {
                if self.ime_target() == Some(id.as_str()) {
                    self.ime_cancel();
                }
                // Focus put the caret at the end, which an overflowing Input would scroll to
                // before the press hits it: the press lands on the text as it showed, from its
                // start.
                if focusing && self.focused.as_deref() == Some(id.as_str()) {
                    self.caret = 0;
                }
                let under = self.place_text_caret_from_pointer(&id);
                if self.select_otp_slot_from_pointer(&id) {
                    self.text_dragging = false;
                } else {
                    match self.user_select_mode(&id) {
                        UserSelectMode::None => {
                            self.selection_anchor = None;
                            self.text_dragging = false;
                        }
                        UserSelectMode::Text => {
                            self.selection_anchor = Some(self.caret);
                            self.text_dragging = true;
                            self.select_field_unit(&id, under);
                        }
                        UserSelectMode::All => {
                            let value_len = self.entries[&id]
                                .node
                                .extra()
                                .value
                                .as_deref()
                                .unwrap_or("")
                                .len();
                            self.selection_anchor = Some(0);
                            self.caret = value_len;
                            self.text_dragging = false;
                        }
                    }
                }
            }
        } else {
            // As in the DOM, focus moves to the deepest pressed node that takes it (a focusable
            // surface inside a Pressable, else the Pressable), or leaves (typing no longer reaches
            // a field the user pressed away from).
            self.text_dragging = false;
            let blurred = match self.press_focus(self.hovered.as_deref()) {
                PressFocus::Focus(id) => self.focus_with_visibility(&id, false),
                PressFocus::Keep => None,
                PressFocus::Release => self.release_focus(),
            };
            events.extend(self.blur_events(blurred));
        }
        if hovered_field {
            self.static_selection = None;
            self.static_text_dragging = false;
        } else if let Some(id) = selectable_text.as_deref() {
            self.begin_static_text_selection(id);
            self.select_static_unit(id);
        } else {
            self.static_selection = None;
            self.static_text_dragging = false;
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        if let Some(id) = self
            .pressed
            .clone()
            .filter(|id| matches!(self.entries[id].node.kind.as_str(), "slider" | "splitter"))
        {
            // A slider jumps to the press; a splitter is grabbed where it is.
            if self.entries[&id].node.kind == "splitter" {
                self.grab_splitter(&id);
            } else {
                events.extend(self.slider_from_pointer(&id));
            }
        }
        events
    }
    /// The node a press shows `:active` now: pressed, with the pointer over it.
    #[cfg_attr(
        not(any(target_os = "android", target_os = "windows")),
        allow(dead_code)
    )]
    pub(crate) fn active_id(&self) -> Option<String> {
        self.pressed
            .clone()
            .filter(|id| self.hovered.as_deref() == Some(id.as_str()))
    }
    /// Keeps `id` `:active` after its press ended, until called with None: a tap's press and
    /// release come together, and no frame would show it pressed.
    pub(crate) fn linger_active(&mut self, id: Option<String>) {
        if self.active_linger != id {
            self.active_linger = id;
            self.refresh_press_groups();
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
    }

    /// The nodes a press is on, the pointer over them or not: the pressed one and one a touch
    /// lingers on (`linger_active`).
    fn press_holders(&self) -> impl Iterator<Item = &str> {
        self.pressed
            .as_deref()
            .into_iter()
            .chain(self.active_linger.as_deref())
    }

    /// The outermost `group` that is or holds `held` in its layer (a portal's stops at the portal,
    /// as its hover path does): what it holds takes `groupActive` while `held` shows `active`,
    /// as an active descendant makes a CSS `.group:active`.
    fn outer_group(&self, held: &str) -> Option<&str> {
        let mut group = None;
        let mut current = self.entries.get(held);
        while let Some(entry) = current {
            if entry.node.style.at(StyleKey::Group).as_bool() == Some(true) {
                group = Some(entry.node.id.as_str());
            }
            if entry.node.portal && self.is_portal_root(&entry.node.id) {
                break;
            }
            current = entry.parent.and_then(|parent| self.entries.get(parent));
        }
        group
    }

    /// The `groupActive`-styled nodes in `held`'s `outer_group`, sorted.
    fn group_members(&self, held: &str) -> Vec<String> {
        if self.index.group_active_styled.is_empty() {
            return Vec::new();
        }
        let Some(group) = self.outer_group(held) else {
            return Vec::new();
        };
        let mut members: Vec<String> = self
            .index
            .group_active_styled
            .iter()
            .filter(|id| self.is_descendant_of(id, group))
            .cloned()
            .collect();
        members.sort_unstable();
        members
    }

    /// Works `press_groups` out for the nodes a press is on now (`press_holders`): when a press
    /// begins or lingers, and when an update may have changed what their groups hold.
    fn refresh_press_groups(&mut self) {
        let worked = |held: Option<&String>| {
            held.map(|held| PressGroup {
                held: held.clone(),
                members: self.group_members(held),
            })
        };
        let pressed = worked(self.pressed.as_ref());
        let linger = worked(self.active_linger.as_ref());
        if pressed == self.press_groups.pressed && linger == self.press_groups.linger {
            return;
        }
        let previous = self.shown_group_members().concat();
        self.press_groups = PressGroups {
            pressed,
            linger,
            generation: self.press_groups.generation + 1,
        };
        let next = self.shown_group_members().concat();
        if previous != next {
            self.invalidate_hover_paint(&previous, &next);
        }
    }

    /// The `groupActive`-styled nodes in the group of the pressed node and of the lingering one:
    /// none for a press that `refresh_press_groups` has not seen (it ended).
    fn press_group_members(&self) -> [&[String]; 2] {
        [
            press_group_for(self.press_groups.pressed.as_ref(), self.pressed.as_deref()),
            press_group_for(
                self.press_groups.linger.as_ref(),
                self.active_linger.as_deref(),
            ),
        ]
    }

    /// Those of `press_group_members` showing `groupActive`: a press shows while the pointer is
    /// over its node, a lingering one until the linger ends.
    fn shown_group_members(&self) -> [&[String]; 2] {
        let [pressed, linger] = self.press_group_members();
        let shown = self.pressed.is_some() && self.hovered == self.pressed;
        [if shown { pressed } else { &[] }, linger]
    }

    /// `group-active:` on `node` (`id`): it styles `groupActive` and is in a `group` with the node
    /// showing `active`.
    fn group_active_for(&self, id: &str, node: &Node) -> bool {
        !self.index.group_active_styled.is_empty()
            && node.style.at(StyleKey::GroupActive).is_object()
            && self
                .shown_group_members()
                .iter()
                .any(|members| holds(members, id))
    }

    /// Whether a press may give `node` (`id`) its look (`active`, `groupActive`), shown now or
    /// not: hit tests take such a box as it rests (`resting_motion`).
    fn press_may_style(&self, id: &str, node: &Node) -> bool {
        if self.pressed.is_none() && self.active_linger.is_none() {
            return false;
        }
        self.press_holders().any(|held| held == id)
            || (node.style.contains(StyleKey::GroupActive)
                && self
                    .press_group_members()
                    .iter()
                    .any(|members| holds(members, id)))
    }

    /// The pointer coming onto or off the pressed node turns its `active` on or off, and the
    /// `groupActive` of its group with it: those nodes repaint too.
    fn invalidate_group_active(&mut self, previous: Option<&str>, next: Option<&str>) {
        if self
            .pressed
            .as_deref()
            .is_some_and(|pressed| previous == Some(pressed) || next == Some(pressed))
        {
            let [members, _] = self.press_group_members();
            if !members.is_empty() {
                let members = members.to_vec();
                self.invalidate_hover_paint(&members, &[]);
            }
        }
    }
    /// The primary button released: `pointerUp` for the nodes that take it, what the release
    /// does (a click, a drop), then `doubleClick` when it ended a second press in a row.
    pub fn pointer_up(&mut self) -> Vec<Event> {
        if self.popup_menu_release(0) || self.edit_menu_release(0) {
            self.press.long_touch = false;
            return vec![];
        }
        if let Some(events) = self.touch_select_release() {
            self.press.long_touch = false;
            return events;
        }
        let mut events = self.report_press_up(0);
        let dragged = self.pointer_drag.as_ref().is_some_and(|drag| drag.active);
        let long_pressed = self.long_pressed();
        events.extend(self.release_primary());
        events.extend(self.report_double_click(!dragged && !long_pressed));
        self.press.unit = None;
        if self.pointer_is_touch() {
            self.touch_released();
        }
        self.press.long_touch = false;
        events
    }
    fn release_primary(&mut self) -> Vec<Event> {
        if let Some(drag) = self.pointer_drag.take()
            && drag.active
        {
            self.text_dragging = false;
            self.static_text_dragging = false;
            self.pressed = None;
            self.pressed_link = None;
            self.pressed_diff_row = None;
            self.hovered = self.hit_root(false);
            self.refresh_hover_chain();
            self.dirty.paint = true;
            self.dirty.full_paint = true;
            let target = self.drop_target_at_pointer(&drag.id);
            return vec![Event::Drop(DragDrop {
                id: drag.id,
                target,
                x: self.mouse.0,
                y: self.mouse.1,
            })];
        }
        self.text_dragging = false;
        self.static_text_dragging = false;
        if self.selection_anchor == Some(self.caret) {
            self.selection_anchor = None;
        }
        let has_selection = self.static_selected_text().is_some();
        if !has_selection {
            self.static_selection = None;
        }
        if self.scroll_drag.take().is_some() {
            self.pressed_link = None;
            return vec![];
        }
        self.hovered = self.hit_root(false);
        self.refresh_hover_chain();
        let mut out = vec![];
        let long_pressed = self.long_press_up();
        // A press under pointer capture belongs to the capturing node (a dragged seek bar): the
        // release clicks nothing else, as a browser targets the click at the captured element.
        // Releasing the button ends capture, as it does in the DOM.
        let captured = self.pointer_capture.take();
        if let Some(id) = self.pressed.take() {
            if !long_pressed
                && captured.as_ref().is_none_or(|captured| *captured == id)
                && self.hovered.as_ref() == Some(&id)
                && matches!(self.entries[&id].node.kind.as_str(), "button" | "pressable")
            {
                out.push(self.click_event(&id, &id));
            }
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        if let Some((id, run)) = self.pressed_link.clone()
            && self
                .entries
                .get(&id)
                .is_some_and(|entry| entry.node.kind == "text")
        {
            self.pressed_link = None;
            // A run clicks unless a drag or a finger's long press selected text: a double
            // click's word still clicks it.
            if (!has_selection || (self.selection_is_click_unit() && !self.press.long_touch))
                && self.text_run_at_pointer().as_ref().map(|(_, r)| r) == Some(&run)
            {
                out.push(self.click_event(&run, &id));
            }
        }
        if let Some((id, href)) = self.pressed_link.take()
            && !has_selection
            && self.selectable_text_hit_root().as_deref() == Some(id.as_str())
            && self.markdown_link_at_pointer(&id).as_deref() == Some(href.as_str())
        {
            out.push(Event::MarkdownLink(MarkdownLink {
                href,
                id: id.to_string(),
            }));
        }
        if !has_selection
            && let Some((id, pressed_index)) = self.pressed_diff_row.take()
            && self.selectable_text_hit_root().as_deref() == Some(id.as_str())
            && self.diff_row_index_at_pointer(&id) == Some(pressed_index)
            && let Some(RichContent::Diff { rows, .. }) = self.entries[&id].node.rich.as_deref()
            && let Some(row) = rows.get(pressed_index)
        {
            if row.file_header {
                if let Some(path) = &row.file_path {
                    out.push(Event::DiffToggleFile(DiffToggleFile {
                        id: id.clone(),
                        path: path.clone(),
                    }));
                }
            } else if row.kind == DiffRowKind::ShowMore {
                if let Some(hidden) = row.hidden_lines {
                    out.push(Event::DiffShowMore(DiffShowMore {
                        hidden,
                        id: id.clone(),
                        path: row.file_path.clone(),
                    }));
                }
            } else if matches!(
                row.kind,
                DiffRowKind::Added | DiffRowKind::Removed | DiffRowKind::Context
            ) {
                out.push(Event::DiffLineClick(DiffLineClick {
                    id: id.clone(),
                    new_line: row.new_line,
                    old_line: row.old_line,
                    path: row.file_path.clone(),
                    text: row.text.clone(),
                }));
            }
        } else {
            self.pressed_diff_row = None;
        }
        out
    }
    #[cfg(test)]
    pub fn wheel(&mut self, delta: f64) -> Vec<Event> {
        self.wheel_2d(0.0, delta)
    }
    pub fn wheel_2d(&mut self, delta_x: f64, delta_y: f64) -> Vec<Event> {
        // The user's own scrolling takes over from a smooth scrollToItem. A wheel's eased
        // vertical notches go on unless this scrolls their area vertically (below).
        self.scroll_animations
            .retain(|_, animation| animation.wheel);
        if self.wheel_markdown(delta_x, delta_y) {
            return vec![];
        }
        if let Some(id) = self.hit_root(true) {
            let entry = &self.entries[&id];
            let speed = if entry.node.kind == "scroll" {
                entry.node.extra().scroll_speed
            } else {
                1.0
            };
            let (dx, dy) = match entry.node.kind.as_str() {
                // Sideways only for one that keeps its lines whole (`scroll_max_x` 0 otherwise).
                "textarea" => (delta_x, delta_y),
                "code" => {
                    let horizontal = if delta_x.abs() > f64::EPSILON {
                        delta_x
                    } else {
                        delta_y
                    };
                    (horizontal, 0.0)
                }
                "scroll" => match entry.node.scroll_orientation.as_str() {
                    "horizontal" => {
                        let horizontal = if delta_x.abs() > f64::EPSILON {
                            delta_x
                        } else {
                            delta_y
                        };
                        (horizontal, 0.0)
                    }
                    "both" => (delta_x, delta_y),
                    _ => (0.0, delta_y),
                },
                _ => (0.0, 0.0),
            };
            let (scroll_x, scroll) = (entry.scroll_x, entry.scroll);
            if dy.abs() > f64::EPSILON {
                self.scroll_animations.remove(&id);
            }
            return self.scroll_to_2d(&id, scroll_x + dx * speed, scroll + dy * speed);
        }
        vec![]
    }
    /// The pointer is over a scrollbar or dragging one: it shows the arrow, as in a
    /// browser, whatever the content under it (a text area's caret, a CSS `cursor`).
    pub(crate) fn pointer_on_scrollbar(&self) -> bool {
        self.scroll_drag.is_some() || self.scrollbar_at_pointer().is_some()
    }
    pub(crate) fn scrollbar_at_pointer(&self) -> Option<(String, ScrollbarAxis, f64)> {
        let id = self.hit_root(true)?;
        let entry = self.entries.get(&id)?;
        if !matches!(entry.node.kind.as_str(), "scroll" | "textarea")
            || (entry.scroll_max <= 0.0 && entry.scroll_max_x <= 0.0)
            || scrollbar_width(&entry.node) <= 0.0
        {
            return None;
        }
        let rect = self.visible_rect(&id)?;
        if entry.scroll_max > 0.0 {
            let track = rect.height() - 12.0;
            let (bar0, bar1) = if entry.node.rtl() {
                (rect.x0, rect.x0 + 10.0)
            } else {
                (rect.x1 - 10.0, rect.x1)
            };
            if track > 0.0
                && self.mouse.0 >= bar0
                && self.mouse.0 <= bar1
                && self.mouse.1 >= rect.y0 + 6.0
                && self.mouse.1 <= rect.y1 - 6.0
            {
                let thumb = (track * rect.height() / (rect.height() + entry.scroll_max))
                    .max(28.0)
                    .min(track);
                let top = rect.y0 + 6.0 + (track - thumb) * entry.scroll / entry.scroll_max;
                let grab = if self.mouse.1 >= top && self.mouse.1 <= top + thumb {
                    self.mouse.1 - top
                } else {
                    thumb / 2.0
                };
                return Some((id, ScrollbarAxis::Vertical, grab));
            }
        }
        if matches!(entry.node.kind.as_str(), "scroll" | "textarea") && entry.scroll_max_x > 0.0 {
            let track = rect.width() - 12.0;
            if track > 0.0
                && self.mouse.1 >= rect.y1 - 10.0
                && self.mouse.1 <= rect.y1
                && self.mouse.0 >= rect.x0 + 6.0
                && self.mouse.0 <= rect.x1 - 6.0
            {
                let thumb = (track * rect.width() / (rect.width() + entry.scroll_max_x))
                    .max(28.0)
                    .min(track);
                let left = rect.x0 + 6.0 + (track - thumb) * entry.scroll_x / entry.scroll_max_x;
                let grab = if self.mouse.0 >= left && self.mouse.0 <= left + thumb {
                    self.mouse.0 - left
                } else {
                    thumb / 2.0
                };
                return Some((id, ScrollbarAxis::Horizontal, grab));
            }
        }
        None
    }
    fn drag_scrollbar(&mut self, id: &str, axis: ScrollbarAxis, grab: f64) -> Vec<Event> {
        self.scroll_animations.remove(id);
        let Some(entry) = self.entries.get(id) else {
            return vec![];
        };
        let Some(rect) = self.visible_rect(id) else {
            return vec![];
        };
        let (track, thumb, pointer, start, max) = match axis {
            ScrollbarAxis::Vertical => {
                let track = rect.height() - 12.0;
                let thumb = (track * rect.height() / (rect.height() + entry.scroll_max))
                    .max(28.0)
                    .min(track);
                (track, thumb, self.mouse.1, rect.y0, entry.scroll_max)
            }
            ScrollbarAxis::Horizontal => {
                let track = rect.width() - 12.0;
                let thumb = (track * rect.width() / (rect.width() + entry.scroll_max_x))
                    .max(28.0)
                    .min(track);
                (track, thumb, self.mouse.0, rect.x0, entry.scroll_max_x)
            }
        };
        let travel = track - thumb;
        if travel <= 0.0 || max <= 0.0 {
            return vec![];
        }
        let offset = ((pointer - grab - start - 6.0) / travel).clamp(0.0, 1.0) * max;
        match axis {
            ScrollbarAxis::Vertical => self.scroll_to_2d(id, entry.scroll_x, offset),
            ScrollbarAxis::Horizontal => self.scroll_to_2d(id, offset, entry.scroll),
        }
    }
    fn scroll_to(&mut self, id: &str, offset: f64) -> Vec<Event> {
        let x = self.entries.get(id).map_or(0.0, |entry| entry.scroll_x);
        self.scroll_to_2d(id, x, offset)
    }
    pub fn request_virtual_scroll_to_item(
        &self,
        id: &str,
        index: usize,
        offset: f64,
        smooth: bool,
    ) -> Result<Vec<Event>, String> {
        if !offset.is_finite() {
            return Err("VirtualList scrollToItem offset must be finite".into());
        }
        // A list that is not on screen (another page, a collapsed panel) has
        // nowhere to scroll, as with `scrollIntoView` on a detached element.
        let Some(entry) = self.entries.get(id) else {
            return Ok(vec![]);
        };
        let metadata =
            entry.node.extra().virtual_list.as_ref().ok_or_else(|| {
                format!("scrollToItem target is not a variable VirtualList: {id}")
            })?;
        if index >= metadata.item_count {
            return Err(format!(
                "VirtualList scrollToItem index {index} is outside itemCount {}",
                metadata.item_count
            ));
        }
        Ok(vec![Event::VirtualListScrollToItem(
            crate::event::VirtualListScrollToItem {
                id: id.to_string(),
                index,
                offset,
                smooth,
            },
        )])
    }
    pub(crate) fn scroll_to_2d(&mut self, id: &str, offset_x: f64, offset_y: f64) -> Vec<Event> {
        if !offset_x.is_finite() || !offset_y.is_finite() {
            return vec![];
        }
        let entry = self.entries.get_mut(id).unwrap();
        let next_x = offset_x.clamp(0.0, entry.scroll_max_x);
        let next_y = offset_y.clamp(0.0, entry.scroll_max);
        if (next_x - entry.scroll_x).abs() < 1e-6 && (next_y - entry.scroll).abs() < 1e-6 {
            return vec![];
        }
        let moved_y = (next_y - entry.scroll).abs() >= 1e-6;
        entry.scroll_x = next_x;
        entry.scroll = next_y;
        self.hover_after_scroll = true;
        let variable_list = entry.node.extra().virtual_list.is_some();
        if variable_list {
            let following_tail = entry
                .node
                .extra()
                .virtual_list
                .as_ref()
                .is_some_and(|metadata| metadata.follow_tail)
                && (next_y - entry.scroll_max).abs() <= 0.5;
            entry.rare_mut().virtual_following_tail = following_tail;
        }
        // A virtual list's vertical scroll paints with the rows JS answers it with; sideways its
        // rows are all there already, and JS, which picks them by the vertical offset alone,
        // hears nothing.
        let virtual_rows = entry
            .node
            .extra()
            .control
            .as_ref()
            .is_some_and(|control| control.role == "virtualList");
        if !moved_y || !virtual_rows {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        if !moved_y && virtual_rows {
            self.finish_scrolled_in_subtrees();
            return vec![];
        }
        // CSS `scrollLeft`: from the start edge, negative leftwards right to left.
        let scroll_left = next_x - rtl_scroll_shift(entry);
        let (offset, max) =
            if entry.node.kind == "scroll" && entry.node.scroll_orientation == "horizontal" {
                (scroll_left, entry.scroll_max_x)
            } else {
                (next_y, entry.scroll_max)
            };
        // Wheel, scrollbar, keyboard and assistive technology; a smooth
        // scrollToItem relabels its steps as "program".
        let events = vec![
            Frequent::Scroll {
                id: id.to_owned(),
                offset,
                max,
                offset_x: scroll_left,
                offset_y: next_y,
                max_x: entry.scroll_max_x,
                max_y: entry.scroll_max,
                source: "user",
            }
            .into(),
        ];
        if variable_list {
            self.refresh_virtual_anchor(id);
        }
        self.finish_scrolled_in_subtrees();
        events
    }

    /// After a scroll, before a pointer hit-tests what it brought near: the subtrees left out
    /// there lay out now. The rest wait until scrolling stops (`deferred_subtrees_at`).
    fn finish_scrolled_in_subtrees(&mut self) {
        if self.deferred_subtrees.is_empty() {
            return;
        }
        self.deferred_subtrees_at = Some(std::time::Instant::now());
        let Some((width, height)) = self.laid_out_size else {
            return;
        };
        match self.finish_near_deferred_subtrees(width, height) {
            Ok(true) => {}
            Ok(false) => {
                self.undefer_subtrees();
                self.dirty.full = true;
                self.dirty.layout = true;
            }
            Err(message) => self.warnings.push(message),
        }
    }

    fn ime_display(&self, id: &str) -> Option<ImeDisplay> {
        let ime = self
            .ime
            .as_ref()
            .filter(|ime| ime.target == id && !ime.preedit.is_empty())?;
        let entry = self.entries.get(id)?;
        if !matches!(entry.node.kind.as_str(), "input" | "textarea") {
            return None;
        }
        let base = entry.node.extra().value.as_deref().unwrap_or("");
        if base != ime.base_value {
            return None;
        }
        let start = floor_boundary(base, ime.replace_start.min(base.len()));
        let end = floor_boundary(base, ime.replace_end.min(base.len())).max(start);
        let mut value = String::with_capacity(base.len() - (end - start) + ime.preedit.len());
        value.push_str(&base[..start]);
        value.push_str(&ime.preedit);
        value.push_str(&base[end..]);
        let marked_range = (start, start + ime.preedit.len());
        let cursor_range = ime.cursor.map(|(anchor, caret)| {
            let anchor = floor_char_boundary(&ime.preedit, anchor.min(ime.preedit.len()));
            let caret = floor_char_boundary(&ime.preedit, caret.min(ime.preedit.len()));
            (start + anchor, start + caret)
        });
        let mut node = (*entry.node).clone();
        node.id = format!("{id}::ime");
        node.key = node.key.ime();
        node.extra_mut().value = Some(value.clone());
        node.extra_mut().placeholder.clear();
        Some(ImeDisplay {
            node,
            value,
            marked_range,
            cursor_range,
        })
    }

    fn prepare_edit_layout(&mut self, id: &str) -> Option<EditLayout> {
        if let Some(display) = self.ime_display(id) {
            let caret = display
                .cursor_range
                .map(|(_, caret)| caret)
                .unwrap_or(display.marked_range.1);
            self.text.prepare(&display.node);
            return Some(EditLayout {
                node: display.node,
                value: display.value,
                caret,
            });
        }
        let entry = self.entries.get(id)?;
        if !matches!(entry.node.kind.as_str(), "input" | "textarea") {
            return None;
        }
        let node = (*entry.node).clone();
        let value = node.extra().value.clone().unwrap_or_default();
        let caret = floor_boundary(&value, self.caret.min(value.len()));
        self.text.prepare(&node);
        Some(EditLayout { node, value, caret })
    }

    pub(crate) fn ime_cursor_area(&mut self) -> Option<BoxRect> {
        let id = self.focused.clone()?;
        if self.text_client(&id).is_some() {
            return self.text_client_caret_area(&id);
        }
        let (caret, content) = self.field_caret_box(&id, None)?;
        let x = caret.x0.clamp(content.x0, content.x1);
        Some(BoxRect::new(x, caret.y0, x + caret.width(), caret.y1))
    }

    /// The caret of text field `id` at byte `index` (None: where its edit shows it, an IME's
    /// included), in root coordinates and wherever it falls, and the field's content box there.
    fn field_caret_box(&mut self, id: &str, index: Option<usize>) -> Option<(BoxRect, BoxRect)> {
        let entry = self.entries.get(id)?;
        if !matches!(entry.node.kind.as_str(), "input" | "textarea") {
            return None;
        }
        let visible = self.visible_rect(id)?;
        let pad = entry.node.insets(StyleKey::Padding);
        let border = entry.node.insets(StyleKey::BorderWidth);
        let scroll = entry.scroll;
        let multiline = entry.node.kind == "textarea";
        let available_width =
            (entry.rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
        let field_scroll = self.input_scroll_x(id);
        let mut layout = self.prepare_edit_layout(id)?;
        if let Some(index) = index {
            layout.caret = floor_boundary(&layout.value, index.min(layout.value.len()));
        }
        let (_, text_height) = self
            .text
            .measure(layout.node.key, multiline.then_some(available_width));
        let wrap_width = field_wrap_width(&layout.node, available_width);
        let cursor = self.field_caret_rect(&layout, wrap_width)?;
        let origin_x = visible.x0 + pad[3] as f64 + border[3] as f64;
        let content_left = origin_x;
        let origin_x = origin_x - field_scroll;
        let origin_y = if multiline {
            visible.y0 + pad[0] as f64 + border[0] as f64 - scroll
        } else {
            visible.y0 + (visible.height() - text_height as f64) / 2.0
        };
        let content_right = visible.x1 - pad[1] as f64 - border[1] as f64;
        let x = origin_x + cursor.x0;
        let y = origin_y + cursor.y0;
        let width = (cursor.x1 - cursor.x0).max(1.0);
        let height = (cursor.y1 - cursor.y0).max(1.0);
        let content = BoxRect::new(
            content_left,
            visible.y0 + f64::from(pad[0] + border[0]),
            content_right.max(content_left),
            visible.y1 - f64::from(pad[2] + border[2]),
        );
        Some((BoxRect::new(x, y, x + width, y + height), content))
    }

    /// The caret of an edited field in its text layout's coordinates. An empty field shows its
    /// placeholder, but CSS puts the caret where an empty line aligns, not at the placeholder's start.
    fn field_caret_rect(
        &mut self,
        layout: &EditLayout,
        wrap_width: Option<f32>,
    ) -> Option<parley::BoundingBox> {
        let display_index = input_display_index(&layout.node, &layout.value, layout.caret);
        let mut cursor = self
            .text
            .caret_rect(layout.node.key, display_index, wrap_width)?;
        if layout.value.is_empty()
            && let Some(width) = wrap_width
        {
            let x = self.text.empty_caret_x(layout.node.key, width);
            cursor.x1 = x + (cursor.x1 - cursor.x0);
            cursor.x0 = x;
        }
        Some(cursor)
    }

    /// Sideways scroll of a single-line `Input`, in its aligned text's coordinates: the content
    /// box shows `[scroll, scroll + width]`. Like a browser's inner editor, a focused field scrolls
    /// just enough to keep the caret in view and a blurred one rests at its start (`0`; a
    /// right-to-left line that overflows starts left of `0`, where `textAlign` placed it).
    /// A `TextArea` that keeps its lines whole scrolls as a scroll area (`scroll_x`), from where
    /// its lines start (left of 0 when right-to-left ones overflow).
    pub(crate) fn input_scroll_x(&mut self, id: &str) -> f64 {
        let Some(entry) = self.entries.get(id) else {
            return 0.0;
        };
        if entry.node.kind == "textarea" {
            return entry.scroll_x + entry.input_scroll_x();
        }
        if entry.node.kind != "input" {
            return 0.0;
        }
        let pad = entry.node.insets(StyleKey::Padding);
        let border = entry.node.insets(StyleKey::BorderWidth);
        let width =
            (entry.rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0);
        let previous = entry.input_scroll_x();
        let focused = self.focused.as_deref() == Some(id);
        let Some(layout) = self.prepare_edit_layout(id) else {
            return 0.0;
        };
        let wrap_width = Some(width as f32);
        let (mut low, mut high) = (0.0_f64, width);
        let length = layout.node.display_text().len();
        for rect in self
            .text
            .range_rects(layout.node.key, 0, length, wrap_width)
        {
            low = low.min(rect.x0);
            high = high.max(rect.x1);
        }
        let mut scroll = if focused { previous } else { 0.0 };
        if focused && let Some(cursor) = self.field_caret_rect(&layout, wrap_width) {
            // One pixel for the caret itself, which paints right of its x.
            if cursor.x0 < scroll {
                scroll = cursor.x0;
            } else if cursor.x0 + 1.0 > scroll + width {
                scroll = cursor.x0 + 1.0 - width;
            }
        }
        let scroll = scroll.clamp(low, (high - width).max(low));
        if let Some(entry) = self.entries.get_mut(id)
            && entry.input_scroll_x().to_bits() != scroll.to_bits()
        {
            entry.rare_mut().input_scroll_x = scroll;
        }
        scroll
    }

    /// Whether a single-line `Input`'s text is wider than its content box.
    fn input_overflows(&mut self, id: &str, width: f32) -> bool {
        let Some(layout) = self.prepare_edit_layout(id) else {
            return false;
        };
        let length = layout.node.display_text().len();
        self.text
            .range_rects(layout.node.key, 0, length, Some(width))
            .iter()
            .any(|rect| rect.x0 < -0.5 || rect.x1 > f64::from(width) + 0.5)
    }

    fn clear_ime_layout(&mut self, target: &str) {
        self.text.layouts.remove(&self.key_of(target).ime());
    }

    pub(crate) fn ime_active(&self) -> bool {
        self.ime.as_ref().is_some_and(|ime| !ime.preedit.is_empty())
            || self.client_composition.is_some()
    }

    pub(crate) fn ime_target(&self) -> Option<&str> {
        self.ime.as_ref().map(|ime| ime.target.as_str())
    }

    pub(crate) fn ime_enabled(&mut self, target: &str) {
        if self.focused.as_deref() == Some(target) {
            self.ime_blocked = None;
        }
    }

    /// Whether the tree cancelled a composition in `target` and ignores the rest of it.
    #[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
    pub(crate) fn ime_blocked_on(&self, target: &str) -> bool {
        self.ime_blocked
            .as_ref()
            .is_some_and(|blocked| blocked.target == target)
    }

    #[cfg(test)]
    pub(crate) fn ime_display_text(&self) -> Option<String> {
        let target = self.ime.as_ref()?.target.as_str();
        self.ime_display(target)
            .map(|display| display.node.display_text())
    }

    #[cfg(test)]
    pub(crate) fn ime_cursor_bytes(&self) -> Option<(usize, usize)> {
        self.ime.as_ref()?.cursor
    }

    #[cfg(test)]
    pub(crate) fn ime_marked_rects(&mut self) -> Vec<BoxRect> {
        let id = match self.ime.as_ref() {
            Some(ime) => ime.target.clone(),
            None => return vec![],
        };
        let Some(display) = self.ime_display(&id) else {
            return vec![];
        };
        let entry = &self.entries[&id];
        let pad = entry.node.insets(StyleKey::Padding);
        let border = entry.node.insets(StyleKey::BorderWidth);
        let available_width =
            (entry.rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
        let wrap_width = field_wrap_width(&entry.node, available_width);
        self.text.prepare(&display.node);
        self.text_range_rects(
            &display.node,
            &display.value,
            display.marked_range.0,
            display.marked_range.1,
            wrap_width,
        )
    }

    /// A scripted IME step in the focused field or text client, as a window's IME events:
    /// `imePreedit` shows `text` composing with the IME's caret or selection at `cursor` (bytes of
    /// `text`; at its end without one; empty text ends it), `imeCommit` enters `text`, `imeCancel`
    /// drops the composition. A field focus came back to has the IME enabled again first, as a
    /// window's has.
    pub fn scripted_ime(
        &mut self,
        action: &str,
        text: &str,
        cursor: Option<(usize, usize)>,
    ) -> Vec<Event> {
        let Some(target) = self.focused.clone() else {
            return vec![];
        };
        if self
            .ime_blocked
            .as_ref()
            .is_some_and(|blocked| blocked.ended && blocked.target == target)
        {
            self.ime_enabled(&target);
        }
        match action {
            "imePreedit" => {
                let end = text.len();
                let cursor = cursor.or_else(|| (end > 0).then_some((end, end)));
                self.ime_preedit(&target, text, cursor);
                vec![]
            }
            "imeCommit" => self.ime_commit(&target, text),
            _ => {
                self.ime_cancel();
                vec![]
            }
        }
    }

    pub(crate) fn ime_preedit(&mut self, target: &str, text: &str, cursor: Option<(usize, usize)>) {
        self.touch_caret();
        let client = self.focused.as_deref() == Some(target) && self.editable_text_client(target);
        if !client
            && (self.focused.as_deref() != Some(target)
                || !self.entries.get(target).is_some_and(|entry| {
                    matches!(entry.node.kind.as_str(), "input" | "textarea")
                        && !entry.node.read_only
                }))
        {
            return;
        }

        if self
            .ime_blocked
            .as_ref()
            .is_some_and(|blocked| blocked.target == target)
        {
            if text.is_empty()
                && let Some(blocked) = self.ime_blocked.as_mut()
            {
                if blocked.boundary_seen {
                    self.ime_blocked = None;
                } else {
                    blocked.boundary_seen = true;
                }
            }
            return;
        }
        if client {
            if !text.is_empty() && self.client_composition.is_none() {
                self.ime_finished = None;
            }
            self.dismiss_touch_select();
            self.text_client_preedit(target, text, cursor);
            return;
        }

        if text.is_empty() {
            if let Some(ime) = self.ime.as_mut().filter(|ime| ime.target == target) {
                ime.preedit.clear();
                ime.cursor = None;
                self.clear_ime_layout(target);
                self.dirty.paint = true;
                self.dirty.full_paint = true;
                self.ensure_focused_textarea_caret_visible();
            }
            return;
        }

        self.dismiss_touch_select();
        let value = self.entries[target]
            .node
            .extra()
            .value
            .clone()
            .unwrap_or_default();
        let restart = self.ime.as_ref().is_none_or(|ime| {
            ime.target != target || ime.base_value != value || ime.preedit.is_empty()
        });
        if restart {
            self.ime_cancel();
            self.ime_blocked = None;
            self.ime_finished = None;
            let caret = floor_boundary(&value, self.caret.min(value.len()));
            let (replace_start, replace_end) = self.selected_range().unwrap_or((caret, caret));
            self.ime = Some(ImeComposition {
                target: target.to_string(),
                base_value: value,
                replace_start,
                replace_end,
                original_caret: self.caret,
                original_anchor: self.selection_anchor,
                preedit: String::new(),
                cursor: None,
            });
        }

        let normalized_cursor = cursor.map(|(anchor, caret)| {
            (
                floor_char_boundary(text, anchor.min(text.len())),
                floor_char_boundary(text, caret.min(text.len())),
            )
        });
        if let Some(ime) = self.ime.as_mut() {
            ime.preedit.clear();
            ime.preedit.push_str(text);
            ime.cursor = normalized_cursor;
        }
        self.clear_ime_layout(target);
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        self.ensure_focused_textarea_caret_visible();
    }

    /// Ends the composition as its field loses focus or the keyboard restarts on it: what it
    /// shows is committed there, as a browser does on blur, and what the IME still sends of it
    /// is ignored (`ime_blocked`). A field that went takes nothing. The commit's events.
    pub(crate) fn ime_finish(&mut self) -> Vec<Event> {
        if let Some(events) = self.text_client_finish() {
            return events;
        }
        let ended = self
            .ime
            .as_ref()
            .filter(|ime| !ime.preedit.is_empty())
            .map(|ime| (ime.target.clone(), ime.preedit.clone()));
        self.ime_finishing = true;
        let events = match &ended {
            Some((target, text)) => self.ime_commit(target, text),
            None => vec![],
        };
        self.ime_finishing = false;
        self.ime_cancel();
        if let Some((target, text)) = ended {
            self.ime_blocked = Some(ImeBlock {
                target,
                boundary_seen: false,
                ended: true,
            });
            if self.ime_reset_commits {
                self.ime_finished = Some(text);
            }
            self.ime_discard = true;
        } else if let Some(blocked) = self.ime_blocked.as_mut() {
            blocked.ended = true;
        }
        events
    }

    /// Whether the platform's IME still holds a composition `ime_finish` committed, once.
    pub(crate) fn take_ime_discard(&mut self) -> bool {
        std::mem::take(&mut self.ime_discard)
    }

    /// The app ends the IME's composition (`endComposition`): committed where it shows, as focus
    /// leaving does, or dropped. Either way the platform's IME lets go of it. The commit's
    /// events (a dropped one's are queued).
    pub(crate) fn end_composition(&mut self, commit: bool) -> Vec<Event> {
        if !self.ime_active() {
            return vec![];
        }
        if commit {
            return self.ime_finish();
        }
        self.ime_cancel();
        self.ime_discard = true;
        vec![]
    }

    /// A key went down: what the IME commits now is the user's, not a finished composition's.
    pub(crate) fn forget_finished_composition(&mut self) {
        self.ime_finished = None;
    }

    /// The app's answer to the user's edits came under a composition on `target` that began
    /// after them: the composition goes on over `incoming` when what the app changed lies wholly
    /// before or after the text it replaces. Whether it did.
    fn rebase_ime(&mut self, target: &str, incoming: &str) -> bool {
        let Some(ime) = self
            .ime
            .as_mut()
            .filter(|ime| ime.target == target && ime.base_value != incoming)
        else {
            return false;
        };
        let base = ime.base_value.as_str();
        let prefix = base
            .char_indices()
            .zip(incoming.chars())
            .find(|((_, ours), theirs)| ours != theirs)
            .map_or_else(|| base.len().min(incoming.len()), |((at, _), _)| at);
        let room = base.len().min(incoming.len()) - prefix;
        let mut suffix = 0;
        for (ours, theirs) in base[prefix..]
            .chars()
            .rev()
            .zip(incoming[prefix..].chars().rev())
        {
            if ours != theirs || suffix + ours.len_utf8() > room {
                break;
            }
            suffix += ours.len_utf8();
        }
        let (old_len, changed_end) = (base.len(), base.len() - suffix);
        if ime.replace_end > prefix && ime.replace_start < changed_end {
            return false;
        }
        let shift = |at: usize| {
            if at >= changed_end {
                at + incoming.len() - old_len
            } else {
                at
            }
        };
        ime.replace_start = shift(ime.replace_start);
        ime.replace_end = shift(ime.replace_end);
        ime.original_caret = shift(ime.original_caret);
        ime.original_anchor = ime.original_anchor.map(shift);
        self.caret = shift(self.caret);
        self.selection_anchor = self.selection_anchor.map(shift);
        ime.base_value = incoming.to_string();
        self.clear_ime_layout(target);
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        true
    }

    pub(crate) fn ime_cancel(&mut self) {
        self.vertical_goal = None;
        self.text_client_cancel();
        let Some(ime) = self.ime.take() else {
            return;
        };
        let boundary_seen = ime.preedit.is_empty();
        self.ime_blocked = Some(ImeBlock {
            target: ime.target.clone(),
            boundary_seen,
            ended: false,
        });
        self.clear_ime_layout(&ime.target);
        if self.focused.as_deref() == Some(ime.target.as_str())
            && let Some(entry) = self.entries.get(&ime.target)
        {
            let value = entry.node.extra().value.as_deref().unwrap_or("");
            self.caret = floor_boundary(value, ime.original_caret.min(value.len()));
            self.selection_anchor = ime
                .original_anchor
                .map(|anchor| floor_boundary(value, anchor.min(value.len())));
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        self.ensure_focused_textarea_caret_visible();
    }

    pub(crate) fn ime_commit(&mut self, target: &str, text: &str) -> Vec<Event> {
        self.vertical_goal = None;
        if self.focused.as_deref() == Some(target) && self.text_client(target).is_some() {
            return self.text_client_commit(target, text);
        }
        if self.focused.as_deref() != Some(target)
            || !self
                .entries
                .get(target)
                .is_some_and(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"))
        {
            return vec![];
        }

        let Some(ime) = self.ime.take() else {
            if self.ime_finished.take().as_deref() == Some(text) {
                return vec![];
            }
            if self
                .ime_blocked
                .as_ref()
                .is_some_and(|blocked| blocked.target == target)
            {
                self.ime_blocked = None;
                return vec![];
            }
            return self.type_text(text);
        };
        if ime.target != target {
            self.ime = Some(ime);
            return vec![];
        }
        self.clear_ime_layout(target);
        if self
            .ime_blocked
            .as_ref()
            .is_some_and(|blocked| blocked.target == target)
        {
            self.ime_blocked = None;
        }

        let multiline = self.entries[target].node.kind == "textarea";
        let current = self.entries[target]
            .node
            .extra()
            .value
            .clone()
            .unwrap_or_default();
        if current != ime.base_value {
            self.caret = floor_boundary(&current, self.caret.min(current.len()));
            self.selection_anchor = None;
            self.dirty.paint = true;
            self.dirty.full_paint = true;
            return vec![];
        }
        let start = floor_boundary(&current, ime.replace_start.min(current.len()));
        let end = floor_boundary(&current, ime.replace_end.min(current.len())).max(start);
        let committed: String = text
            .chars()
            .filter(|ch| !ch.is_control() || (multiline && *ch == '\n'))
            .collect();
        let mut value = current;
        value.replace_range(start..end, &committed);
        if self.entries[target].node.kind == "input"
            && self.entries[target].node.input_type == "number"
            && !valid_number_edit(&value)
        {
            let base = self.entries[target]
                .node
                .extra()
                .value
                .as_deref()
                .unwrap_or("");
            self.caret = floor_boundary(base, ime.original_caret.min(base.len()));
            self.selection_anchor = ime
                .original_anchor
                .map(|anchor| floor_boundary(base, anchor.min(base.len())));
            self.dirty.paint = true;
            self.dirty.full_paint = true;
            return vec![];
        }
        self.caret = start + committed.len();
        self.selection_anchor = None;
        self.commit_edit(
            target.to_string(),
            ime.base_value,
            (ime.original_caret, ime.original_anchor),
            value,
            EditKind::Other,
            true,
        )
    }

    fn selected_range(&self) -> Option<(usize, usize)> {
        let anchor = self.selection_anchor?;
        let id = self.focused.as_ref()?;
        if !matches!(self.entries[id].node.kind.as_str(), "input" | "textarea") {
            return None;
        }
        if self.user_select_mode(id) == UserSelectMode::None {
            return None;
        }
        let value = self.entries[id].node.extra().value.as_deref().unwrap_or("");
        let a = floor_boundary(value, anchor.min(value.len()));
        let b = floor_boundary(value, self.caret.min(value.len()));
        (a != b).then_some((a.min(b), a.max(b)))
    }
    pub fn selected_text(&self) -> Option<String> {
        if let Some(id) = self.focused.as_ref()
            && matches!(self.entries[id].node.kind.as_str(), "input" | "textarea")
        {
            if self.entries[id].node.kind == "input"
                && self.entries[id].node.input_type == "password"
            {
                return None;
            }
            let value = self.entries[id].node.extra().value.as_deref().unwrap_or("");
            if let Some((start, end)) = self.selected_range() {
                return Some(value[start..end].to_string());
            }
        }
        self.static_selected_text()
    }
    /// The selectable text Select All takes in whole while no control has focus: the text,
    /// markdown or code the page's selection ends in.
    fn static_select_all_target(&self) -> Option<String> {
        let id = &self.static_selection.as_ref()?.focus_id;
        let entry = self.entries.get(id)?;
        (matches!(entry.node.kind.as_str(), "text" | "markdown" | "code")
            && self.user_select_mode(id) != UserSelectMode::None)
            .then(|| id.clone())
    }
    pub fn key(&mut self, key: &str) -> Vec<Event> {
        self.key_toward(key, None)
    }
    /// `key`; with `toward` (`navigate_focus`'s direction), an arrow that nothing takes (no open
    /// menu, focused control, group or text caret moves with it) moves focus that way
    /// (`move_focus_toward`).
    fn key_toward(
        &mut self,
        key: &str,
        toward: Option<crate::protocol::FocusNavigation>,
    ) -> Vec<Event> {
        // Ctrl+Tab is Tab, except in a text client that takes Tab: there it is the way out.
        let leaves_client = matches!(key, "ModTab" | "ShiftModTab");
        let key = match key {
            "ModTab" => "Tab",
            "ShiftModTab" => "ShiftTab",
            _ => key,
        };
        // A key that types no character ends the type-ahead string (Space goes on with it).
        if !matches!(key, "Space" | "ShiftSpace") {
            self.type_ahead = None;
        }
        if self.popup_menu_key(key) || self.edit_menu_key(key) {
            return vec![];
        }
        // `toward` outside an open popup (`in_open_popup`, which takes it as its keys): a control
        // takes it only along its own axis and up to its end, a group moves to its nearest member
        // that way on screen, never wrapping, and the app never gets it as a key event (a
        // widget's arrows could keep it), so a controller always gets out.
        let bounded = toward.filter(|_| {
            !self
                .focused
                .as_deref()
                .is_some_and(|id| self.in_open_popup(id))
        });
        self.dismiss_touch_select();
        if key == "ContextMenu" {
            return self.keyboard_context();
        }
        let (editable_focus, client) =
            match self.focused.as_deref().and_then(|id| self.entries.get(id)) {
                Some(entry) => {
                    let client = entry.node.extra().text_client.as_deref();
                    (
                        client.is_some()
                            || matches!(entry.node.kind.as_str(), "input" | "textarea"),
                        client.map(|client| (client.tab && !leaves_client, client.read_only)),
                    )
                }
                None => (false, None),
            };
        // In a text field Shift+Space types a space, as Space does.
        let key = if editable_focus && key == "ShiftSpace" {
            "Space"
        } else {
            key
        };
        let key = self.plain_mod_space(key);
        // `onKeyDown` of a focused field or focus target: queued, so it follows what the key did.
        if bounded.is_none()
            && let Some(id) = self.focused.as_deref().filter(|id| {
                self.entries
                    .get(*id)
                    .is_some_and(|entry| entry.node.report_keys)
            })
        {
            self.pending_interaction_events
                .push(Event::Key(Key::new(id, key)));
        }
        self.pending_roving = None;
        if !matches!(
            key,
            "ArrowUp"
                | "ArrowDown"
                | "ShiftArrowUp"
                | "ShiftArrowDown"
                | "PageUp"
                | "PageDown"
                | "ShiftPageUp"
                | "ShiftPageDown"
        ) {
            self.vertical_goal = None;
        }
        if key == "Escape" && self.pointer_drag.as_ref().is_some_and(|drag| drag.active) {
            return self.cancel_pointer_drag();
        }
        if key_reveals_focus(key, editable_focus) {
            self.set_focus_visible(true);
        }
        if let Some(client) = client
            && let Some(events) = self.text_client_key(key, client)
        {
            self.vertical_goal = None;
            return events;
        }
        let named = key;
        let key = if !editable_focus && matches!(key, "ShiftEnter" | "ModEnter") {
            "Enter"
        } else if !editable_focus {
            // Word navigation and the text's start and end only mean something inside a text
            // field.
            match key {
                "WordLeft" => "ArrowLeft",
                "WordRight" => "ArrowRight",
                "ShiftWordLeft" => "ShiftArrowLeft",
                "ShiftWordRight" => "ShiftArrowRight",
                "WordBackspace" | "LineBackspace" => "Backspace",
                "WordDelete" | "LineDelete" => "Delete",
                "ModHome" => "Home",
                "ModEnd" => "End",
                "ShiftModHome" => "ShiftHome",
                "ShiftModEnd" => "ShiftEnd",
                _ => key,
            }
        } else {
            key
        };
        if key == "Tab" || key == "ShiftTab" {
            let ids = self.focus_order();
            if !ids.is_empty() {
                let index = self
                    .focused
                    .as_ref()
                    .and_then(|id| ids.iter().position(|i| i == id));
                // From a scroll area `navigateFocus` rests on, Tab goes on from where it is.
                let stop = self
                    .focused
                    .as_deref()
                    .filter(|id| index.is_none() && self.focus_stop.as_deref() == Some(*id));
                let next = if let Some(stop) = stop {
                    let after = ids.partition_point(|id| {
                        self.document_order(id, stop) == std::cmp::Ordering::Less
                    });
                    if key == "ShiftTab" {
                        (after + ids.len() - 1) % ids.len()
                    } else {
                        after % ids.len()
                    }
                } else if key == "ShiftTab" {
                    index.map_or(ids.len() - 1, |i| (i + ids.len() - 1) % ids.len())
                } else {
                    index.map_or(0, |i| (i + 1) % ids.len())
                };
                let how = FocusHow {
                    visible: true,
                    scroll: true,
                    select_all: true,
                };
                let blurred = self.focus_by(&ids[next], how);
                if blurred.is_some() {
                    return self.blur_events(blurred);
                }
            }
            return vec![];
        }
        if key == "SelectAll" && self.focused.is_none() {
            if let Some(id) = self.static_select_all_target() {
                let atomic_root = (self.user_select_mode(&id) == UserSelectMode::All)
                    .then(|| self.user_select_all_root(&id).unwrap_or_else(|| id.clone()));
                self.static_selection = Some(StaticTextSelection {
                    anchor_id: id.clone(),
                    anchor: 0,
                    focus_id: id.clone(),
                    focus: self.entries[&id].node.text.len(),
                    atomic_root,
                });
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
            return vec![];
        }
        let Some(id) = self.focused.clone() else {
            return match toward {
                Some(toward) => self.move_focus_toward(toward, None),
                None => self.scroll_for_key(None, key),
            };
        };
        if self.ime_target() == Some(id.as_str())
            && matches!(self.entries[&id].node.kind.as_str(), "input" | "textarea")
        {
            if self.ime_active() {
                if key == "Escape" {
                    self.ime_cancel();
                }
                return vec![];
            } else {
                self.ime_cancel();
            }
        }
        // A grid's cell or column header moves in two dimensions (a date grid: a day, a week, a
        // month on; a data grid's rows and columns): where its keys go is its widget's to work
        // out, with Shift too (a range, a column moved), and F2 (edit the cell). A column header
        // also takes the word modifier with Left and Right (resize the column), and a cell that
        // gives its column (`aria.colIndex`: a data grid's) Ctrl/Cmd with Home and End (the
        // grid's first and last cell); a date grid's day takes those as Home and End.
        // `navigateFocus` moves among the cells itself, as in any group.
        if bounded.is_none()
            && let Some(role) = self.entries[&id]
                .node
                .extra()
                .control
                .as_ref()
                .map(|control| control.role.as_str())
                .filter(|role| matches!(*role, "gridcell" | "columnheader"))
        {
            let forwarded = if (role == "columnheader" && matches!(named, "WordLeft" | "WordRight"))
                || (role == "gridcell"
                    && matches!(named, "ModHome" | "ModEnd")
                    && self.entries[&id]
                        .node
                        .extra()
                        .aria
                        .as_deref()
                        .is_some_and(|aria| aria.col_index.is_some()))
            {
                Some(named)
            } else {
                matches!(
                    key,
                    "ArrowLeft"
                        | "ArrowRight"
                        | "ArrowUp"
                        | "ArrowDown"
                        | "Home"
                        | "End"
                        | "PageUp"
                        | "PageDown"
                        | "ShiftArrowLeft"
                        | "ShiftArrowRight"
                        | "ShiftArrowUp"
                        | "ShiftArrowDown"
                        | "ShiftHome"
                        | "ShiftEnd"
                        | "ShiftPageUp"
                        | "ShiftPageDown"
                        | "F2"
                )
                .then_some(key)
            };
            if let Some(key) = forwarded {
                return vec![Event::Key(Key::new(id, key))];
            }
        }
        if let Some(events) = self.multiselect_key(&id, key) {
            return events;
        }
        // `navigateFocus` gives a tree item only the Right that opens it and the Left that closes
        // it (mirrored right to left, as its widget reads them).
        if let Some(control) = self.entries[&id].node.extra().control.as_ref()
            && control.role == "treeitem"
            && matches!(key, "ArrowLeft" | "ArrowRight")
            && (bounded.is_none() || {
                let along = if self.entries[&id].node.rtl() {
                    mirrored_arrow(key)
                } else {
                    key
                };
                control.expanded == Some(along == "ArrowLeft")
            })
        {
            return vec![Event::Key(Key::new(id, key))];
        }
        // Menus: a popup trigger (a button with `expanded`) opens on Up/Down, and an item
        // of a vertical menu moves to the next menu or into a submenu on Left/Right.
        if bounded.is_none()
            && let Some(control) = self.entries[&id].node.extra().control.as_ref()
            && ((control.role == "button"
                && control.expanded.is_some()
                && matches!(key, "ArrowDown" | "ArrowUp"))
                || (self.in_vertical_menu(&id) && matches!(key, "ArrowLeft" | "ArrowRight")))
        {
            return vec![Event::Key(Key::new(id, key))];
        }
        if bounded.is_none()
            && self.entries[&id]
                .node
                .extra()
                .control
                .as_ref()
                .is_some_and(|control| control.role == "select")
            && matches!(key, "ArrowDown" | "ArrowUp" | "Home" | "End" | "Escape")
        {
            return vec![Event::Key(Key::new(id, key))];
        }
        if matches!(key, "Space" | "ShiftSpace") && !editable_focus && self.space_types_ahead(&id) {
            return vec![];
        }
        let node = &self.entries[&id].node;
        let is_link = node
            .extra()
            .control
            .as_ref()
            .is_some_and(|control| control.role == "link");
        if matches!(node.kind.as_str(), "button" | "pressable")
            && (key == "Enter" || (matches!(key, "Space" | "ShiftSpace") && !is_link))
        {
            return vec![Event::Click(Click::of(id))];
        }
        // Left and Right follow what they show: right to left, the next item (and a larger
        // value) is on the left, as a browser's radio buttons, tabs and range inputs go.
        let along = if self.entries[&id].node.rtl() {
            mirrored_arrow(key)
        } else {
            key
        };
        // The keys a slider or splitter does not use (Space, a splitter's other arrows) scroll,
        // as a browser's range input leaves them.
        if self.entries[&id].node.kind == "slider" {
            let control = self.entries[&id].node.extra().control.as_ref().unwrap();
            // A browser's big step: a tenth of the range, never less than a step.
            let page = ((control.max - control.min) / 10.0).max(control.step);
            let vertical = control.orientation == "vertical";
            let value = match if vertical { key } else { along } {
                "ArrowRight" | "ArrowUp" => Some(control.value + control.step),
                "ArrowLeft" | "ArrowDown" => Some(control.value - control.step),
                "PageUp" => Some(control.value + page),
                "PageDown" => Some(control.value - page),
                "Home" => Some(control.min),
                "End" => Some(control.max),
                _ => None,
            };
            // As an Android SeekBar: only the arrows along it, and one past its end moves focus.
            let along_it = matches!(key, "ArrowUp" | "ArrowDown") == vertical;
            if let Some(value) = value.filter(|_| bounded.is_none() || along_it) {
                let events = self.set_slider(&id, value);
                if let (true, Some(toward)) = (events.is_empty(), bounded) {
                    return self.move_focus_toward(toward, None);
                }
                return events;
            }
        }
        if self.entries[&id].node.kind == "splitter" {
            let control = self.entries[&id].node.extra().control.as_ref().unwrap();
            let value = match (control.orientation.as_str(), along) {
                ("vertical", "ArrowDown") | ("horizontal", "ArrowRight") => {
                    Some(control.value + control.step)
                }
                ("vertical", "ArrowUp") | ("horizontal", "ArrowLeft") => {
                    Some(control.value - control.step)
                }
                (_, "Home") => Some(control.min),
                (_, "End") => Some(control.max),
                _ => None,
            };
            if let Some(value) = value {
                let events = self.set_slider(&id, value);
                if let (true, Some(toward)) = (events.is_empty(), bounded) {
                    return self.move_focus_toward(toward, None);
                }
                return events;
            }
        }
        if bounded.is_none()
            && let Some(control) = &self.entries[&id].node.extra().control
            && !control.group.is_empty()
            && matches!(control.role.as_str(), "radio" | "tab")
            && matches!(
                key,
                "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End"
            )
        {
            let group = control.group.clone();
            let choices: Vec<_> = self
                .order()
                .iter()
                .filter(|candidate| {
                    self.interactive(self.entries.id(**candidate))
                        && self.entries[*candidate]
                            .node
                            .extra()
                            .control
                            .as_ref()
                            .is_some_and(|c| c.group == group)
                })
                .map(|&candidate| self.entries.id(candidate).to_string())
                .collect();
            if choices.is_empty() {
                return vec![];
            }
            let index = choices
                .iter()
                .position(|candidate| candidate == &id)
                .unwrap_or(0);
            let next = match along {
                "Home" => 0,
                "End" => choices.len() - 1,
                "ArrowLeft" | "ArrowUp" => (index + choices.len() - 1) % choices.len(),
                _ => (index + 1) % choices.len(),
            };
            let blurred = self.focus(&choices[next].clone());
            let mut events = vec![Event::Click(Click::of(&choices[next]))];
            if let Some(blurred) = blurred {
                events.push(Event::Blur(Target::new(blurred)));
            }
            return events;
        }
        if let Some(group) = self.roving_group(&id).map(str::to_string)
            && matches!(
                key,
                "ArrowUp" | "ArrowDown" | "Home" | "End" | "PageUp" | "PageDown"
            )
            && self
                .entries
                .get(&group)
                .and_then(|entry| entry.node.extra().control.as_ref())
                .is_some_and(|control| control.role == "grid" && control.orientation == "vertical")
        {
            let events = self.rove_grid(&id, &group, key);
            // Past its first or last row (none left to mount), it leaves the grid.
            if let Some(toward) = bounded
                && events.is_empty()
                && self.pending_roving.is_none()
            {
                return self.move_focus_toward(toward, None);
            }
            return events;
        }
        // `navigateFocus`'s direction in any other group (radios, tabs, a toggle group, a date
        // grid's days, a tree's items, a navigation menu's triggers and open links): the nearest
        // member that way on screen (`nearest_toward`), chosen as an arrow chooses a radio or a
        // tab; with none that way, focus leaves the group.
        if let Some(toward) = bounded
            && let Some(group) = self
                .roving_group(&id)
                .and_then(|group| self.entries.key(group))
        {
            let scan = self.focus_scan();
            let members = scan
                .takers
                .iter()
                .filter(|member| member.group == Some(group) && Some(member.key) != scan.focused)
                .filter_map(|member| Some((member.key, member.shown?)));
            let target = self
                .visible_rect(&id)
                .and_then(|from| nearest_toward(from, members, toward))
                .map(|key| self.entries.id(key).to_string());
            let Some(target) = target else {
                return self.move_focus_toward(toward, Some(scan));
            };
            let chooses = self.entries[&id]
                .node
                .extra()
                .control
                .as_ref()
                .is_some_and(|control| {
                    !control.group.is_empty() && matches!(control.role.as_str(), "radio" | "tab")
                });
            let blurred = self.focus(&target);
            let mut events: Vec<Event> = chooses
                .then(|| Event::Click(Click::of(target)))
                .into_iter()
                .collect();
            events.extend(blurred.map(|blurred| Event::Blur(Target::new(blurred))));
            return events;
        }
        if let Some(group) = self.roving_group(&id).map(str::to_string)
            && (self
                .entries
                .get(&group)
                .and_then(|entry| entry.node.extra().control.as_ref())
                .is_some_and(|control| {
                    matches!(
                        control.role.as_str(),
                        "navigation" | "togglegroup" | "tree" | "grid"
                    )
                })
                || self.entries[&id]
                    .node
                    .extra()
                    .control
                    .as_ref()
                    .is_some_and(|control| {
                        matches!(
                            control.role.as_str(),
                            "toggle" | "menuitem" | "treeitem" | "row"
                        )
                    }))
            && (if self
                .entries
                .get(&group)
                .and_then(|entry| entry.node.extra().control.as_ref())
                .is_some_and(|control| matches!(control.role.as_str(), "tree" | "grid"))
                || self.entries[&id]
                    .node
                    .extra()
                    .control
                    .as_ref()
                    .is_some_and(|control| matches!(control.role.as_str(), "treeitem" | "row"))
            {
                matches!(key, "ArrowUp" | "ArrowDown" | "Home" | "End")
            } else {
                // A navigation group with an orientation roves along it only: a
                // horizontal menu bar leaves Up/Down to its buttons (they open menus).
                match self
                    .entries
                    .get(&group)
                    .and_then(|entry| entry.node.extra().control.as_ref())
                    .filter(|control| control.role == "navigation")
                    .map(|control| control.orientation.as_str())
                {
                    Some("horizontal") => {
                        matches!(key, "ArrowLeft" | "ArrowRight" | "Home" | "End")
                    }
                    Some("vertical") => matches!(key, "ArrowUp" | "ArrowDown" | "Home" | "End"),
                    _ => matches!(
                        key,
                        "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End"
                    ),
                }
            })
        {
            let choices: Vec<_> = self
                .order()
                .iter()
                .filter(|candidate| {
                    self.interactive(self.entries.id(**candidate))
                        && self.roving_group(self.entries.id(**candidate)) == Some(group.as_str())
                })
                .map(|&candidate| self.entries.id(candidate).to_string())
                .collect();
            if choices.is_empty() {
                return vec![];
            }
            let index = choices
                .iter()
                .position(|candidate| candidate == &id)
                .unwrap_or(0);
            let next = match along {
                "Home" => 0,
                "End" => choices.len() - 1,
                "ArrowLeft" | "ArrowUp" => (index + choices.len() - 1) % choices.len(),
                _ => (index + 1) % choices.len(),
            };
            return self
                .focus(&choices[next].clone())
                .map_or_else(Vec::new, |blurred| vec![Event::Blur(Target::new(blurred))]);
        }
        if !matches!(self.entries[&id].node.kind.as_str(), "input" | "textarea") {
            // A focus target with `onKeyDown` takes its keys itself (a terminal, a game).
            if self.entries[&id].node.report_keys && bounded.is_none() {
                return vec![];
            }
            // What an open Select leaves of the D-pad does what its keys do.
            return match bounded {
                Some(toward) => self.move_focus_toward(toward, None),
                None => self.scroll_for_key(Some(&id), key),
            };
        }
        let user_select = self.user_select_mode(&id);
        let multiline = self.entries[&id].node.kind == "textarea";
        let value = self.entries[&id]
            .node
            .extra()
            .value
            .clone()
            .unwrap_or_default();
        self.caret = floor_boundary(&value, self.caret.min(value.len()));
        self.touch_caret();
        let origin = (self.caret, self.selection_anchor);
        if user_select == UserSelectMode::None {
            self.selection_anchor = None;
        }
        match key {
            "Undo" => return self.undo_edit(&id, false),
            "Redo" => return self.undo_edit(&id, true),
            _ => {}
        }
        let submit_on_enter = !multiline || self.entries[&id].node.submit_on_enter;
        if key == "ModEnter"
            || (submit_on_enter && key == "Enter")
            || (!multiline && key == "ShiftEnter")
        {
            return vec![Event::Submit(TextValue {
                id,
                value,
                edits: None,
            })];
        }
        let selecting =
            key.starts_with("Shift") && key != "ShiftEnter" && user_select != UserSelectMode::None;
        let key = key.strip_prefix("Shift").unwrap_or(key);
        if user_select == UserSelectMode::All && (selecting || key == "SelectAll") {
            self.selection_anchor = Some(0);
            self.caret = value.len();
            if multiline {
                self.ensure_focused_textarea_caret_visible();
            }
            self.dirty.paint = true;
            self.dirty.full_paint = true;
            return vec![];
        }
        if selecting && self.selection_anchor.is_none() {
            self.selection_anchor = Some(self.caret);
        }
        match key {
            "SelectAll" => {
                if user_select == UserSelectMode::Text {
                    self.selection_anchor = Some(0);
                    self.caret = value.len();
                }
            }
            "Home" => {
                self.caret = if multiline {
                    self.textarea_visual_edge(&id, false).unwrap_or(0)
                } else {
                    0
                };
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "End" => {
                self.caret = if multiline {
                    self.textarea_visual_edge(&id, true).unwrap_or(value.len())
                } else {
                    value.len()
                };
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "ModHome" | "ModEnd" => {
                self.caret = if key == "ModHome" { 0 } else { value.len() };
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "PageUp" | "PageDown" if multiline => {
                let direction = if key == "PageUp" { -1.0 } else { 1.0 };
                if let Some(next) = self.textarea_page(&id, direction) {
                    self.caret = next;
                }
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "ArrowLeft" => {
                self.caret = previous_boundary(&value, self.caret);
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "ArrowRight" => {
                self.caret = next_boundary(&value, self.caret);
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "WordLeft" => {
                self.caret = previous_word_boundary(&value, self.caret);
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "WordRight" => {
                self.caret = next_word_boundary(&value, self.caret);
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "ArrowUp" if multiline => {
                if let Some(next) = self.textarea_vertical_index(&id, -1.0, None) {
                    self.caret = next;
                }
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "ArrowDown" if multiline => {
                if let Some(next) = self.textarea_vertical_index(&id, 1.0, None) {
                    self.caret = next;
                }
                if !selecting {
                    self.selection_anchor = None;
                }
            }
            "Enter" if multiline => {
                let mut changed = value.clone();
                if let Some((start, end)) = self.selected_range() {
                    changed.replace_range(start..end, "");
                    self.caret = start;
                }
                changed.insert(self.caret, '\n');
                self.caret += 1;
                self.selection_anchor = None;
                return self.commit_edit(id, value, origin, changed, EditKind::Other, true);
            }
            "Backspace" | "Delete" | "WordBackspace" | "WordDelete" | "LineBackspace"
            | "LineDelete" => {
                let mut changed = value.clone();
                if let Some((start, end)) = self.selected_range() {
                    changed.replace_range(start..end, "");
                    self.caret = start;
                } else if matches!(key, "Backspace" | "WordBackspace" | "LineBackspace") {
                    let start = match key {
                        "Backspace" => previous_boundary(&value, self.caret),
                        "WordBackspace" => previous_word_boundary(&value, self.caret),
                        // To the start of the line the caret is on (macOS Cmd+Backspace).
                        _ if multiline => self.textarea_visual_edge(&id, false).unwrap_or(0),
                        _ => 0,
                    }
                    .min(self.caret);
                    changed.replace_range(start..self.caret, "");
                    self.caret = start;
                } else {
                    let end = match key {
                        "Delete" => next_boundary(&value, self.caret),
                        "WordDelete" => next_word_boundary(&value, self.caret),
                        _ if multiline => {
                            self.textarea_visual_edge(&id, true).unwrap_or(value.len())
                        }
                        _ => value.len(),
                    }
                    .max(self.caret);
                    changed.replace_range(self.caret..end, "");
                }
                self.selection_anchor = None;
                if changed == value {
                    // Backspace at the start or Delete at the end: nothing to edit.
                    return vec![];
                }
                let kind = if origin.1.is_some_and(|anchor| anchor != origin.0) {
                    EditKind::Other
                } else {
                    EditKind::Delete
                };
                return self.commit_edit(id, value, origin, changed, kind, false);
            }
            _ => {
                return toward.map_or_else(Vec::new, |toward| self.move_focus_toward(toward, None));
            }
        }
        // A caret at the edge it moves toward leaves the field.
        if let Some(toward) = toward
            && (self.caret, self.selection_anchor) == origin
        {
            return self.move_focus_toward(toward, None);
        }
        if multiline {
            self.ensure_focused_textarea_caret_visible();
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        vec![]
    }
    /// Text typed on the keyboard: into the focused text field, or, while something else has
    /// focus, the type-ahead of the collection holding it (`collection::type_ahead`).
    pub fn type_text(&mut self, text: &str) -> Vec<Event> {
        if self.edit_menu_open() || self.popup_menu_open() {
            return vec![];
        }
        if let Some((id, editable)) = self
            .focused
            .as_deref()
            .and_then(|id| Some((id.to_string(), !self.text_client(id)?.read_only)))
        {
            self.dismiss_touch_select();
            self.vertical_goal = None;
            return self.text_client_input(&id, text, editable);
        }
        match self.focused.clone() {
            Some(id) if !self.text_field_focused() => {
                self.dismiss_touch_select();
                self.vertical_goal = None;
                self.ime_cancel();
                self.type_ahead(&id, text)
            }
            _ => self.insert_text(text),
        }
    }
    /// Whether the node with focus is a text field (read-only or not).
    pub(crate) fn text_field_focused(&self) -> bool {
        self.focused
            .as_deref()
            .and_then(|id| self.entries.get(id))
            .is_some_and(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"))
    }
    /// `text` into the focused text field, typed or pasted; nothing when no field has focus.
    pub fn insert_text(&mut self, text: &str) -> Vec<Event> {
        self.dismiss_touch_select();
        self.vertical_goal = None;
        self.ime_cancel();
        let Some(id) = self.focused.clone() else {
            return vec![];
        };
        if !matches!(self.entries[&id].node.kind.as_str(), "input" | "textarea") {
            return vec![];
        }
        let multiline = self.entries[&id].node.kind == "textarea";
        let mut value = self.entries[&id]
            .node
            .extra()
            .value
            .clone()
            .unwrap_or_default();
        let before = value.clone();
        let origin = (self.caret, self.selection_anchor);
        if let Some((start, end)) = self.selected_range() {
            value.replace_range(start..end, "");
            self.caret = start;
        }
        self.caret = floor_boundary(&value, self.caret.min(value.len()));
        // Pasted Windows (\r\n) and old Mac (\r) line breaks are one \n, as in an HTML
        // textarea; a text area keeps tabs, which it draws as tab stops.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text: String = text
            .chars()
            .filter(|c| !c.is_control() || (multiline && matches!(c, '\n' | '\t')))
            .collect();
        // `maxLength`: only what fits after the selection it replaces goes in.
        let text = match self.entries[&id].node.extra().max_length {
            Some(max) => {
                let room = max.saturating_sub(value.chars().count());
                text.chars().take(room).collect()
            }
            None => text,
        };
        if text.is_empty() && value == before {
            self.caret = origin.0;
            self.selection_anchor = origin.1;
            return vec![];
        }
        value.insert_str(self.caret, &text);
        if self.entries[&id].node.kind == "input"
            && self.entries[&id].node.input_type == "number"
            && !valid_number_edit(&value)
        {
            return vec![];
        }
        self.caret += text.len();
        self.selection_anchor = None;
        let replaced = origin.1.is_some_and(|anchor| anchor != origin.0);
        let kind = if replaced || text.chars().count() > 1 {
            EditKind::Other
        } else {
            EditKind::Insert
        };
        let boundary = text.ends_with(char::is_whitespace);
        self.commit_edit(id, before, origin, value, kind, boundary)
    }
    /// Records a user edit in the per-field undo history, then applies it.
    /// Consecutive typing or deletion coalesces into one step; an external
    /// (controlled) value change invalidates the history for that field.
    fn commit_edit(
        &mut self,
        id: String,
        before: String,
        origin: (usize, Option<usize>),
        value: String,
        kind: EditKind,
        boundary: bool,
    ) -> Vec<Event> {
        let node = &self.entries[&id].node;
        // A read-only field, or an edit that would grow a field past `maxLength`, keeps
        // its value and the caret it had (IME, accessibility and keys all land here).
        let too_long = node.extra().max_length.is_some_and(|max| {
            let count = value.chars().count();
            count > max && count > before.chars().count()
        });
        if (node.read_only && !self.ime_finishing) || too_long {
            self.caret = origin.0;
            self.selection_anchor = origin.1;
            return vec![];
        }
        if before != value {
            let now = self.motion_time_ms;
            let history = self.edit_history.entry(id.clone()).or_default();
            if history.value.as_deref() != Some(before.as_str()) {
                history.undo.clear();
                history.redo.clear();
                history.last_kind = None;
            }
            let coalesce = kind != EditKind::Other
                && history.last_kind == Some(kind)
                && now - history.last_ms <= EDIT_COALESCE_MS
                && !history.undo.is_empty();
            if coalesce && let Some(step) = history.undo.last_mut() {
                step.extend(&before, &value);
            } else {
                history
                    .undo
                    .push(EditStep::between(&value, &before, origin.0, origin.1));
                if history.undo.len() > EDIT_HISTORY_LIMIT {
                    history.undo.remove(0);
                }
            }
            history.redo.clear();
            history.value = Some(value.clone());
            history.last_kind = (!boundary && kind != EditKind::Other).then_some(kind);
            history.last_ms = now;
        }
        self.set_input(id, value)
    }
    /// A controlled field that answers the latest user edit with the value it had
    /// just before that edit rejected the edit: drop that one step and keep the
    /// rest of the history. Any other external change is not recognised here.
    fn revert_rejected_edit(
        &mut self,
        id: &str,
        current: Option<&str>,
        next: Option<&str>,
    ) -> bool {
        let Some(history) = self.edit_history.get_mut(id) else {
            return false;
        };
        let rejected = history.value.as_deref() == current
            && history.redo.is_empty()
            && history.undo.last().is_some_and(|step| {
                step.reaches(current.unwrap_or_default(), next.unwrap_or_default())
            });
        if !rejected {
            return false;
        }
        history.undo.pop();
        history.value = next.map(str::to_string);
        history.last_kind = None;
        true
    }
    fn undo_edit(&mut self, id: &str, redo: bool) -> Vec<Event> {
        self.vertical_goal = None;
        if self.entries[id].node.read_only {
            return vec![];
        }
        let current = self.entries[id]
            .node
            .extra()
            .value
            .clone()
            .unwrap_or_default();
        let Some(history) = self.edit_history.get_mut(id) else {
            return vec![];
        };
        if history.value.as_deref() != Some(current.as_str()) {
            self.edit_history.remove(id);
            return vec![];
        }
        let (from, to) = if redo {
            (&mut history.redo, &mut history.undo)
        } else {
            (&mut history.undo, &mut history.redo)
        };
        let Some(step) = from.pop() else {
            return vec![];
        };
        let value = step.apply(&current);
        to.push(EditStep {
            start: step.start,
            len: step.text.len(),
            text: current[step.start..step.start + step.len].to_owned(),
            caret: self.caret,
            anchor: self.selection_anchor,
        });
        history.value = Some(value.clone());
        history.last_kind = None;
        let len = value.len();
        self.caret = floor_boundary(&value, step.caret.min(len));
        self.selection_anchor = step
            .anchor
            .map(|anchor| floor_boundary(&value, anchor.min(len)));
        self.set_input(id.to_string(), value)
    }
    /// Bytes the undo and redo steps of a field hold.
    #[cfg(test)]
    pub(crate) fn edit_history_bytes(&self, id: &str) -> usize {
        self.edit_history.get(id).map_or(0, |history| {
            history
                .undo
                .iter()
                .chain(&history.redo)
                .map(|step| std::mem::size_of::<EditStep>() + step.text.capacity())
                .sum()
        })
    }
    fn set_input(&mut self, id: String, value: String) -> Vec<Event> {
        let entry = self.entries.get_mut(&id).unwrap();
        // Styled runs (a rich text area) stay on the text they styled until the app answers.
        let extra = entry.node.extra_mut();
        let previous = extra.value.as_deref().unwrap_or("");
        shift_runs(&mut extra.runs, previous, &value);
        extra.value = Some(value.clone());
        entry.measure_dirty = true;
        self.dirty_entries.insert(self.key_of(&id));
        self.text.layouts.remove(&self.key_of(&id));
        // As a value the app sets (`reconcile_node`): the field lays out again, and what holds it
        // only where its box can change (`compute_within_boundaries`).
        self.dirty.layout = true;
        self.dirty.text = true;
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        self.touch_caret();
        let edits = match self.edits.get_mut(&id) {
            Some(edits) => {
                *edits = edits.saturating_add(1);
                *edits
            }
            None => {
                self.edits.insert(id.clone(), 1);
                1
            }
        };
        vec![Event::Change(TextValue {
            id,
            value,
            edits: Some(edits),
        })]
    }

    pub(crate) fn accessibility_text_selection(&self, id: &str) -> Option<(usize, usize)> {
        if self.focused.as_deref() != Some(id) {
            return None;
        }
        let entry = self.entries.get(id)?;
        if !matches!(entry.node.kind.as_str(), "input" | "textarea") {
            return None;
        }
        if self.user_select_mode(id) == UserSelectMode::None {
            return None;
        }
        let value = entry.node.extra().value.as_deref().unwrap_or("");
        let focus = floor_boundary(value, self.caret.min(value.len()));
        let anchor = self
            .selection_anchor
            .map(|anchor| floor_boundary(value, anchor.min(value.len())))
            .unwrap_or(focus);
        Some((anchor, focus))
    }

    pub(crate) fn accessibility_text_lines(
        &mut self,
        id: &str,
        value: &str,
    ) -> Vec<AccessibilityTextLine> {
        let Some(entry) = self.entries.get(id) else {
            return vec![];
        };
        if !matches!(entry.node.kind.as_str(), "input" | "textarea") {
            return vec![];
        }
        let node = entry.node.clone();
        let scroll = entry.scroll;
        let rect = entry.rect;
        let Some(visible) = self.visible_rect(id) else {
            return vec![];
        };
        let pad = node.insets(StyleKey::Padding);
        let border = node.insets(StyleKey::BorderWidth);
        let multiline = node.kind == "textarea";
        let available_width =
            (rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
        let field_scroll = self.input_scroll_x(id);
        self.text.prepare(&node);
        let (_, text_height) = self
            .text
            .measure(self.key_of(id), multiline.then_some(available_width));
        let wrap_width = field_wrap_width(&node, available_width);
        let origin_x = visible.x0 + pad[3] as f64 + border[3] as f64 - field_scroll;
        let origin_y = if multiline {
            visible.y0 + pad[0] as f64 + border[0] as f64 - scroll
        } else {
            visible.y0 + (visible.height() - text_height as f64) / 2.0
        };
        let mut lines = self
            .text
            .accessibility_lines(self.key_of(id), value, wrap_width);
        for line in &mut lines {
            line.x0 += origin_x;
            line.x1 += origin_x;
            line.y0 += origin_y;
            line.y1 += origin_y;
        }
        lines
    }

    pub(crate) fn accessibility_selection_dragging(&self) -> bool {
        self.text_dragging
    }

    pub(crate) fn accessibility_focus(&mut self, id: &str) -> Vec<Event> {
        let blurred = self.focus(id);
        self.blur_events(blurred)
    }

    pub(crate) fn accessibility_blur(&mut self, id: &str) -> Vec<Event> {
        if self.focused.as_deref() != Some(id) {
            return vec![];
        }
        let blurred = self.blur();
        self.blur_events(blurred)
    }

    pub(crate) fn accessibility_click(&self, id: &str) -> Vec<Event> {
        if !self.accessibility_interactive(id) {
            return vec![];
        }
        let node = &self.entries[id].node;
        if matches!(node.kind.as_str(), "button" | "pressable") {
            vec![Event::Click(Click::of(id))]
        } else {
            vec![]
        }
    }

    pub(crate) fn accessibility_context(&self, id: &str) -> Vec<Event> {
        if !self.accessibility_interactive(id) {
            return vec![];
        }
        let Some(rect) = self.visible_rect(id) else {
            return vec![];
        };
        vec![Event::Context(Context {
            id: self.context_menu_owner(id).to_string(),
            seq: None,
            x: rect.center().x,
            y: rect.center().y,
        })]
    }

    fn valid_accessibility_text_value(&self, id: &str, value: &str) -> bool {
        let Some(entry) = self.entries.get(id) else {
            return false;
        };
        if !self.accessibility_interactive(id)
            || !matches!(entry.node.kind.as_str(), "input" | "textarea")
            || value
                .chars()
                .any(|ch| ch.is_control() && !(entry.node.kind == "textarea" && ch == '\n'))
        {
            return false;
        }
        entry.node.kind != "input" || entry.node.input_type != "number" || valid_number_edit(value)
    }

    pub(crate) fn accessibility_set_text_value(&mut self, id: &str, value: &str) -> Vec<Event> {
        self.vertical_goal = None;
        if !self.valid_accessibility_text_value(id, value) {
            return vec![];
        }
        if self.ime_target() == Some(id) {
            self.ime_cancel();
        }
        let origin = (self.caret, self.selection_anchor);
        if self.focused.as_deref() == Some(id) {
            self.caret = value.len();
            self.selection_anchor = None;
        }
        let before = self
            .entries
            .get(id)
            .and_then(|entry| entry.node.extra().value.clone())
            .unwrap_or_default();
        self.commit_edit(
            id.to_string(),
            before,
            origin,
            value.to_string(),
            EditKind::Other,
            true,
        )
    }

    pub(crate) fn accessibility_replace_selected_text(
        &mut self,
        id: &str,
        replacement: &str,
    ) -> Vec<Event> {
        self.vertical_goal = None;
        if self.focused.as_deref() != Some(id) {
            return vec![];
        }
        let Some(entry) = self.entries.get(id) else {
            return vec![];
        };
        if !matches!(entry.node.kind.as_str(), "input" | "textarea") {
            return vec![];
        }
        let mut value = entry.node.extra().value.clone().unwrap_or_default();
        let (start, end) = self
            .selected_range()
            .unwrap_or_else(|| (self.caret.min(value.len()), self.caret.min(value.len())));
        value.replace_range(start..end, replacement);
        if !self.valid_accessibility_text_value(id, &value) {
            return vec![];
        }
        self.ime_cancel();
        let origin = (self.caret, self.selection_anchor);
        let before = self.entries[id]
            .node
            .extra()
            .value
            .clone()
            .unwrap_or_default();
        self.caret = start + replacement.len();
        self.selection_anchor = None;
        self.commit_edit(id.to_string(), before, origin, value, EditKind::Other, true)
    }

    pub(crate) fn accessibility_set_text_selection(
        &mut self,
        id: &str,
        anchor_character: usize,
        focus_character: usize,
    ) -> Vec<Event> {
        self.vertical_goal = None;
        let Some(entry) = self.entries.get(id) else {
            return vec![];
        };
        if entry.node.extra().text_client.is_some() {
            if self.is_virtual_parked(id) || !self.takes_focus(id) {
                return vec![];
            }
            return self.text_client_set_selection(id, (anchor_character, focus_character));
        }
        if !self.accessibility_interactive(id)
            || !matches!(entry.node.kind.as_str(), "input" | "textarea")
        {
            return vec![];
        }
        let user_select = self.user_select_mode(id);
        if user_select == UserSelectMode::None {
            return vec![];
        }
        let value = entry.node.extra().value.clone().unwrap_or_default();
        let multiline = entry.node.kind == "textarea";
        let byte_at_character = |character: usize| {
            value
                .grapheme_indices(true)
                .nth(character)
                .map(|(index, _)| index)
                .unwrap_or(value.len())
        };
        let mut anchor = byte_at_character(anchor_character);
        let mut focus = byte_at_character(focus_character);
        if user_select == UserSelectMode::All && anchor != focus {
            anchor = 0;
            focus = value.len();
        }
        let events = self.accessibility_focus(id);
        self.ime_cancel();
        self.caret = focus;
        self.selection_anchor = (anchor != focus).then_some(anchor);
        if multiline {
            self.ensure_focused_textarea_caret_visible();
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        events
    }

    pub(crate) fn accessibility_set_numeric_value(&mut self, id: &str, value: f64) -> Vec<Event> {
        if !self.accessibility_interactive(id)
            || !self
                .entries
                .get(id)
                .is_some_and(|entry| matches!(entry.node.kind.as_str(), "slider" | "splitter"))
        {
            return vec![];
        }
        self.set_slider(id, value)
    }

    pub(crate) fn accessibility_adjust_numeric(&mut self, id: &str, direction: f64) -> Vec<Event> {
        let Some(control) = self
            .entries
            .get(id)
            .filter(|_| self.accessibility_interactive(id))
            .and_then(|entry| entry.node.extra().control.as_ref())
        else {
            return vec![];
        };
        self.set_slider(id, control.value + control.step * direction.signum())
    }

    pub(crate) fn accessibility_scroll_by(
        &mut self,
        id: &str,
        direction_x: f64,
        direction_y: f64,
        page: bool,
    ) -> Vec<Event> {
        if !self.accessibility_in_scope(id) {
            return vec![];
        }
        let Some(entry) = self.entries.get(id) else {
            return vec![];
        };
        if !matches!(entry.node.kind.as_str(), "scroll" | "textarea")
            || (entry.scroll_max <= 0.0 && entry.scroll_max_x <= 0.0)
        {
            return vec![];
        }
        let rect = self.visible_rect(id);
        let amount_x = if page {
            rect.map_or(120.0, |rect| (rect.width() - 24.0).max(36.0))
        } else {
            36.0
        };
        let amount_y = if page {
            rect.map_or(120.0, |rect| (rect.height() - 24.0).max(36.0))
        } else {
            36.0
        };
        self.scroll_to_2d(
            id,
            entry.scroll_x + amount_x * direction_x.signum(),
            entry.scroll + amount_y * direction_y.signum(),
        )
    }

    pub(crate) fn accessibility_set_scroll(
        &mut self,
        id: &str,
        offset_x: f64,
        offset_y: f64,
    ) -> Vec<Event> {
        if !self.accessibility_in_scope(id) {
            return vec![];
        }
        let Some(entry) = self.entries.get(id) else {
            return vec![];
        };
        if !matches!(entry.node.kind.as_str(), "scroll" | "textarea")
            || (entry.scroll_max <= 0.0 && entry.scroll_max_x <= 0.0)
        {
            return vec![];
        }
        self.scroll_to_2d(id, offset_x, offset_y)
    }

    pub(crate) fn accessibility_scroll_into_view(&mut self, id: &str) -> Vec<Event> {
        if !self.accessibility_in_scope(id) {
            return vec![];
        }
        if let Err(message) = self.finish_deferred_holding(id) {
            self.warnings.push(message);
        }
        let mut ancestors = Vec::new();
        let mut parent = self.entries[id].parent;
        while let Some(parent_key) = parent {
            let entry = &self.entries[parent_key];
            parent = entry.parent;
            if matches!(entry.node.kind, NodeKind::Scroll | NodeKind::Textarea)
                && (entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0)
            {
                ancestors.push(entry.node.id.clone());
            }
        }
        let mut events = Vec::new();
        for ancestor in ancestors {
            let (Some(target), Some(viewport)) =
                (self.visible_rect(id), self.visible_rect(&ancestor))
            else {
                continue;
            };
            let delta_x = if target.x0 < viewport.x0 {
                target.x0 - viewport.x0
            } else if target.x1 > viewport.x1 {
                target.x1 - viewport.x1
            } else {
                0.0
            };
            let delta_y = if target.y0 < viewport.y0 {
                target.y0 - viewport.y0
            } else if target.y1 > viewport.y1 {
                target.y1 - viewport.y1
            } else {
                0.0
            };
            if delta_x != 0.0 || delta_y != 0.0 {
                let entry = &self.entries[&ancestor];
                let (x, y) = (entry.scroll_x + delta_x, entry.scroll + delta_y);
                events.extend(self.scroll_to_2d(&ancestor, x, y));
            }
        }
        events
    }

    pub(crate) fn accessibility_scroll_text_position_into_view(
        &mut self,
        id: &str,
        character: usize,
        alignment: Option<AccessibilityScrollAlignment>,
    ) -> Vec<Event> {
        if !self.accessibility_in_scope(id) {
            return vec![];
        }
        let Some(entry) = self.entries.get(id) else {
            return vec![];
        };
        if !matches!(entry.node.kind.as_str(), "input" | "textarea") {
            return self.accessibility_scroll_into_view(id);
        }
        let value = entry.node.extra().value.clone().unwrap_or_default();
        let byte = value
            .grapheme_indices(true)
            .nth(character)
            .map(|(index, _)| index)
            .unwrap_or(value.len());
        let multiline = entry.node.kind == "textarea";
        let display_byte = input_display_index(&entry.node, &value, byte);
        let mut events = Vec::new();

        if multiline {
            let Some((width, viewport_height, _)) = self.textarea_metrics(id) else {
                return vec![];
            };
            self.text.prepare(&self.entries[id].node.clone());
            if let Some(cursor) =
                self.text
                    .position_rect(self.key_of(id), display_byte, Some(width))
            {
                let current = self.entries[id].scroll;
                let next = match alignment {
                    Some(AccessibilityScrollAlignment::Top) => cursor.y0,
                    Some(AccessibilityScrollAlignment::Bottom) => cursor.y1 - viewport_height,
                    None if cursor.y0 < current => cursor.y0,
                    None if cursor.y1 > current + viewport_height => cursor.y1 - viewport_height,
                    None => current,
                };
                if next != current {
                    events.extend(self.scroll_to(id, next));
                }
            }
        }

        if let Some(alignment) = alignment {
            let mut ancestors = Vec::new();
            let mut parent = self.entries[id].parent;
            while let Some(parent_key) = parent {
                let entry = &self.entries[parent_key];
                parent = entry.parent;
                if matches!(entry.node.kind, NodeKind::Scroll | NodeKind::Textarea)
                    && (entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0)
                {
                    ancestors.push(entry.node.id.clone());
                }
            }
            for ancestor in ancestors {
                let Some(target) = self.accessibility_text_position_rect(id, display_byte) else {
                    break;
                };
                let Some(viewport) = self.visible_rect(&ancestor) else {
                    continue;
                };
                let delta_x = if target.x0 < viewport.x0 {
                    target.x0 - viewport.x0
                } else if target.x1 > viewport.x1 {
                    target.x1 - viewport.x1
                } else {
                    0.0
                };
                let delta_y = match alignment {
                    AccessibilityScrollAlignment::Top => target.y0 - viewport.y0,
                    AccessibilityScrollAlignment::Bottom => target.y1 - viewport.y1,
                };
                if delta_x != 0.0 || delta_y != 0.0 {
                    let entry = &self.entries[&ancestor];
                    let (x, y) = (entry.scroll_x + delta_x, entry.scroll + delta_y);
                    events.extend(self.scroll_to_2d(&ancestor, x, y));
                }
            }
        } else {
            events.extend(self.accessibility_scroll_into_view(id));
        }
        events
    }

    fn accessibility_text_position_rect(
        &mut self,
        id: &str,
        display_byte: usize,
    ) -> Option<BoxRect> {
        let entry = self.entries.get(id)?;
        if !matches!(entry.node.kind.as_str(), "input" | "textarea") {
            return self.visible_rect(id);
        }
        let node = entry.node.clone();
        let scroll = entry.scroll;
        let rect = entry.rect;
        let visible = self.visible_rect(id)?;
        let pad = node.insets(StyleKey::Padding);
        let border = node.insets(StyleKey::BorderWidth);
        let multiline = node.kind == "textarea";
        let available_width =
            (rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
        let field_scroll = self.input_scroll_x(id);
        self.text.prepare(&node);
        let (_, text_height) = self
            .text
            .measure(self.key_of(id), multiline.then_some(available_width));
        let cursor = self.text.position_rect(
            self.key_of(id),
            display_byte,
            field_wrap_width(&node, available_width),
        )?;
        let origin_x = visible.x0 + pad[3] as f64 + border[3] as f64 - field_scroll;
        let origin_y = if multiline {
            visible.y0 + pad[0] as f64 + border[0] as f64 - scroll
        } else {
            visible.y0 + (visible.height() - text_height as f64) / 2.0
        };
        Some(BoxRect::new(
            origin_x + cursor.x0,
            origin_y + cursor.y0,
            origin_x + cursor.x1.max(cursor.x0 + 1.0),
            origin_y + cursor.y1.max(cursor.y0 + 1.0),
        ))
    }

    fn static_text_index_from_pointer(&mut self, id: &str) -> Option<usize> {
        self.static_text_hit_from_pointer(id)
            .map(|(index, _)| index)
    }

    /// Where the pointer is in selectable static text `id`: the caret index nearest it and the
    /// index of the character under it.
    pub(super) fn static_text_hit_from_pointer(&mut self, id: &str) -> Option<(usize, usize)> {
        let entry = self.entries.get(id)?;
        if !matches!(
            entry.node.kind.as_str(),
            "text" | "markdown" | "code" | "diff"
        ) || self.user_select_mode(id) == UserSelectMode::None
        {
            return None;
        }
        let node = entry.node.clone();
        let rect = self.visible_rect(id).unwrap_or(entry.rect);
        let pad = node.insets(StyleKey::Padding);
        let border = node.insets(StyleKey::BorderWidth);
        if node.kind == "diff" {
            let x = (self.mouse.0 - rect.x0 - pad[3] as f64 - border[3] as f64).max(0.0) as f32;
            let y = (self.mouse.1 - rect.y0 - pad[0] as f64 - border[0] as f64).max(0.0) as f32;
            let (index, upstream) = self.text.diff_hit_at(&node, x, y)?;
            return Some((index, character_under(&node.text, index, upstream)));
        }
        let width =
            (entry.rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
        let x = (self.mouse.0
            - rect.x0
            - pad[3] as f64
            - border[3] as f64
            - f64::from(self.text.code_gutter_width(&node))
            + if node.kind == "code" {
                entry.scroll_x
            } else {
                0.0
            })
        .max(0.0) as f32;
        let y = (self.mouse.1 - rect.y0 - pad[0] as f64 - border[0] as f64).max(0.0) as f32;
        self.text.prepare(&node);
        let (index, upstream) = self.text.hit_at(
            self.key_of(id),
            x,
            y,
            (node.kind != "code").then_some(width),
        )?;
        let index = floor_boundary(&node.text, index.min(node.text.len()));
        Some((index, character_under(&node.text, index, upstream)))
    }

    /// The clickable inline run (`<a>`, a `<span onClick>`) under the pointer:
    /// `(text node id, run id)`. A run behind another node does not count.
    pub(crate) fn text_run_at_pointer(&mut self) -> Option<(String, String)> {
        if self.run_texts.is_empty() {
            return None;
        }
        let candidates: Vec<String> = self.run_texts.iter().cloned().collect();
        for id in candidates {
            let Some(rect) = self.visible_rect(&id) else {
                continue;
            };
            if !rect.contains(vello::kurbo::Point::new(self.mouse.0, self.mouse.1))
                || !self.enabled_chain(&id)
            {
                continue;
            }
            let hovered = self.hit_root(false);
            if let Some(top) = hovered.as_deref() {
                let mut current = Some(id.as_str());
                let mut inside = false;
                while let Some(node) = current {
                    if node == top {
                        inside = true;
                        break;
                    }
                    current = self
                        .entries
                        .get(node)
                        .and_then(|entry| self.entries.parent_of(entry));
                }
                if !inside {
                    continue;
                }
            }
            let entry = &self.entries[&id];
            let node = entry.node.clone();
            let pad = node.insets(StyleKey::Padding);
            let border = node.insets(StyleKey::BorderWidth);
            let width = (entry.rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64)
                .max(0.0) as f32;
            let x = (self.mouse.0 - rect.x0 - pad[3] as f64 - border[3] as f64) as f32;
            let y = (self.mouse.1 - rect.y0 - pad[0] as f64 - border[0] as f64) as f32;
            self.text.prepare(&node);
            let Some(index) =
                self.text
                    .index_at(self.key_of(&id), x.max(0.0), y.max(0.0), Some(width))
            else {
                continue;
            };
            // index_at snaps to the nearest caret; require the pointer over ink.
            let text = node.display_text();
            let hit = crate::text::text_runs(&node, text.len(), &text)
                .into_iter()
                .find(|run| {
                    run.id.is_some()
                        && self
                            .text
                            .shown_range_rects(self.key_of(&id), run.start, run.end, Some(width))
                            .iter()
                            .any(|r| {
                                f64::from(x) >= r.x0
                                    && f64::from(x) <= r.x1
                                    && f64::from(y) >= r.y0
                                    && f64::from(y) <= r.y1
                            })
                        && (run.start..=run.end).contains(&index)
                });
            if let Some(run) = hit {
                return Some((id, run.id.unwrap_or_default().to_string()));
            }
        }
        None
    }

    fn markdown_link_at_pointer(&mut self, id: &str) -> Option<String> {
        if self.entries.get(id)?.node.kind != "markdown" {
            return None;
        }
        let index = self.static_text_index_from_pointer(id)?;
        let RichContent::Text { spans, .. } = self.entries[id].node.rich.as_ref()?.as_ref() else {
            return None;
        };
        spans
            .iter()
            .find(|span| span.href.is_some() && span.range.contains(&index))
            .and_then(|span| span.href.clone())
    }

    fn diff_row_index_at_pointer(&self, id: &str) -> Option<usize> {
        let entry = self.entries.get(id)?;
        if entry.node.kind != "diff" {
            return None;
        }
        let rect = self.visible_rect(id).unwrap_or(entry.rect);
        let pad = entry.node.insets(StyleKey::Padding);
        let border = entry.node.insets(StyleKey::BorderWidth);
        let y = self.mouse.1 - rect.y0 - pad[0] as f64 - border[0] as f64;
        if y < 0.0 {
            return None;
        }
        let line_height = f64::from(
            entry
                .node
                .line_height_px(entry.node.font_size(13.0), 1.5)
                .max(1.0),
        );
        let index = (y / line_height).floor() as usize;
        let RichContent::Diff { rows, .. } = entry.node.rich.as_ref()?.as_ref() else {
            return None;
        };
        (index < rows.len()).then_some(index)
    }

    fn static_selection_range_for(&self, id: &str) -> Option<(usize, usize)> {
        let selection = self.static_selection.as_ref()?;
        if self.is_virtual_parked(id) {
            return None;
        }
        let entry = self.entries.get(id)?;
        if !matches!(
            entry.node.kind.as_str(),
            "text" | "markdown" | "code" | "diff"
        ) || self.user_select_mode(id) == UserSelectMode::None
        {
            return None;
        }
        let value = &entry.node.text;
        if let Some(root) = selection.atomic_root.as_deref() {
            if !self.is_descendant_of(id, root) || value.is_empty() {
                return None;
            }
            return Some((0, value.len()));
        }

        let order = self.order();
        let index_of = |id: &str| {
            let key = self.entries.key(id)?;
            order.iter().position(|&candidate| candidate == key)
        };
        let anchor_index = index_of(&selection.anchor_id)?;
        let focus_index = index_of(&selection.focus_id)?;
        let current_index = index_of(id)?;
        let anchor = floor_boundary(
            self.entries.get(&selection.anchor_id)?.node.text.as_str(),
            selection.anchor,
        );
        let focus = floor_boundary(
            self.entries.get(&selection.focus_id)?.node.text.as_str(),
            selection.focus,
        );

        if anchor_index == focus_index {
            if current_index != anchor_index {
                return None;
            }
            let (start, end) = (anchor.min(focus), anchor.max(focus));
            return (start != end).then_some((start, end));
        }

        let (start_index, start_offset, end_index, end_offset) = if anchor_index < focus_index {
            (anchor_index, anchor, focus_index, focus)
        } else {
            (focus_index, focus, anchor_index, anchor)
        };
        if current_index < start_index || current_index > end_index {
            return None;
        }
        let (start, end) = if current_index == start_index {
            (start_offset.min(value.len()), value.len())
        } else if current_index == end_index {
            (0, end_offset.min(value.len()))
        } else {
            (0, value.len())
        };
        (start != end).then_some((start, end))
    }

    fn static_selected_text(&self) -> Option<String> {
        let mut parts = Vec::new();
        for id in self.order() {
            let Some((start, end)) = self.static_selection_range_for(self.entries.id(*id)) else {
                continue;
            };
            // As a browser copies: what `visibility` hides is not text on the page.
            if self.hidden(*id) {
                continue;
            }
            let node = &self.entries[id].node;
            let part = node
                .rich
                .as_ref()
                .and_then(|rich| rich.copy_text(&node.text, start..end))
                .or_else(|| crate::text::visible_text(node, start..end))
                // A text's U+FFFC is where a control in its lines lies, not text.
                .map(|part| match node.kind {
                    NodeKind::Text => part.replace(crate::text::INLINE_OBJECT, ""),
                    _ => part,
                });
            if let Some(part) = part
                && !part.is_empty()
            {
                parts.push(part);
            }
        }
        (!parts.is_empty()).then(|| parts.join("\n"))
    }

    fn selection_rects(
        &mut self,
        id: &str,
        start: usize,
        end: usize,
        width: Option<f32>,
    ) -> Vec<BoxRect> {
        let node = self.entries[id].node.clone();
        let value = node.extra().value.clone().unwrap_or_default();
        self.text_range_rects(&node, &value, start, end, width)
    }

    fn text_range_rects(
        &mut self,
        node: &Node,
        value: &str,
        start: usize,
        end: usize,
        width: Option<f32>,
    ) -> Vec<BoxRect> {
        let start = floor_boundary(value, start.min(value.len()));
        let end = floor_boundary(value, end.min(value.len())).max(start);
        if start == end {
            return vec![];
        }
        let display_start = input_display_index(node, value, start);
        let display_end = input_display_index(node, value, end);
        self.text
            .range_rects(node.key, display_start, display_end, width)
            .into_iter()
            .filter(|rect| rect.x1 > rect.x0 && rect.y1 > rect.y0)
            .map(|rect| BoxRect::new(rect.x0, rect.y0, rect.x1, rect.y1))
            .collect()
    }

    /// InputOTP: its transparent input spans every slot, so a text hit test
    /// would put the caret wherever the (tiny) value text happens to end.
    /// Map the click to the nearest slot instead: a filled slot selects its
    /// character so typing replaces it; an empty one puts the caret at the end.
    fn select_otp_slot_from_pointer(&mut self, id: &str) -> bool {
        let slot = self
            .entries
            .values()
            .filter_map(|entry| {
                let control = entry.node.extra().control.as_ref()?;
                (control.role == "otpSlot" && control.group == id).then(|| {
                    let rect = self.visible_rect(&entry.node.id).unwrap_or(entry.rect);
                    let distance = if self.mouse.0 < rect.x0 {
                        rect.x0 - self.mouse.0
                    } else if self.mouse.0 > rect.x1 {
                        self.mouse.0 - rect.x1
                    } else {
                        0.0
                    };
                    (distance, control.value.max(0.0) as usize)
                })
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, slot)) = slot else {
            return false;
        };
        let value = self.entries[id].node.extra().value.as_deref().unwrap_or("");
        let starts: Vec<usize> = value
            .grapheme_indices(true)
            .map(|(start, _)| start)
            .collect();
        if let Some(start) = starts.get(slot).copied() {
            self.selection_anchor = Some(start);
            self.caret = starts.get(slot + 1).copied().unwrap_or(value.len());
        } else {
            self.selection_anchor = None;
            self.caret = value.len();
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        self.touch_caret();
        true
    }

    /// Places the caret of field `id` at the pointer; the index of the character under it.
    fn place_text_caret_from_pointer(&mut self, id: &str) -> Option<usize> {
        // The point is in the field's scrolled, aligned line: the same origin paint draws it at.
        let field_scroll = self.input_scroll_x(id);
        let entry = &self.entries[id];
        let pad = entry.node.insets(StyleKey::Padding);
        let border = entry.node.insets(StyleKey::BorderWidth);
        let rect = self.visible_rect(id).unwrap_or(entry.rect);
        let width =
            (entry.rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
        let x = ((self.mouse.0 - rect.x0 - pad[3] as f64 - border[3] as f64).max(0.0)
            + field_scroll) as f32;
        let multiline = entry.node.kind == "textarea";
        let y = if multiline {
            (self.mouse.1 - rect.y0 - pad[0] as f64 - border[0] as f64 + entry.scroll).max(0.0)
                as f32
        } else {
            0.0
        };
        let value = entry.node.extra().value.as_deref().unwrap_or("");
        let wrap_width = field_wrap_width(&entry.node, width);
        let (index, upstream) = self.text.hit_at(self.key_of(id), x, y, wrap_width)?;
        self.caret = input_actual_index(&entry.node, value, index);
        let under = character_under(value, self.caret, upstream);
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        self.touch_caret();
        Some(under)
    }

    /// The caret index of text field `id` nearest `point` (root coordinates), past its edges
    /// too: a dragged touch handle reaches text scrolled out of view.
    fn field_index_at(&mut self, id: &str, point: (f64, f64)) -> Option<usize> {
        let field_scroll = self.input_scroll_x(id);
        let entry = &self.entries[id];
        let pad = entry.node.insets(StyleKey::Padding);
        let border = entry.node.insets(StyleKey::BorderWidth);
        let rect = self.visible_rect(id).unwrap_or(entry.rect);
        let width =
            (entry.rect.width() - (pad[1] + pad[3] + border[1] + border[3]) as f64).max(0.0) as f32;
        let x = (point.0 - rect.x0 - pad[3] as f64 - border[3] as f64 + field_scroll) as f32;
        let y = if entry.node.kind == "textarea" {
            (point.1 - rect.y0 - pad[0] as f64 - border[0] as f64 + entry.scroll).max(0.0) as f32
        } else {
            0.0
        };
        let value = entry.node.extra().value.as_deref().unwrap_or("");
        let wrap_width = field_wrap_width(&entry.node, width);
        let (index, _) = self.text.hit_at(self.key_of(id), x, y, wrap_width)?;
        Some(input_actual_index(&entry.node, value, index))
    }

    fn textarea_metrics(&self, id: &str) -> Option<(f32, f64, String)> {
        let entry = self.entries.get(id)?;
        if entry.node.kind != "textarea" {
            return None;
        }
        let (width, height) = textarea_viewport(&entry.node, entry.rect);
        Some((
            width,
            height,
            entry.node.extra().value.clone().unwrap_or_default(),
        ))
    }

    #[cfg(test)]
    pub(crate) fn has_vertical_goal_for_test(&self) -> bool {
        self.vertical_goal.is_some()
    }
    /// Moves focus and caret without the input paths that clear the goal column.
    #[cfg(test)]
    pub(crate) fn place_caret_for_test(&mut self, id: &str, caret: usize) -> bool {
        self.focused = Some(id.to_string());
        self.caret = caret;
        self.selection_anchor = None;
        self.vertical_goal.is_some()
    }
    #[cfg(test)]
    pub(crate) fn caret_for_test(&self) -> usize {
        self.caret
    }

    /// Where the caret goes a line (`page`: None) or `page` px up or down, at the column a run of
    /// vertical moves started from.
    fn textarea_vertical_index(
        &mut self,
        id: &str,
        direction: f32,
        page: Option<f32>,
    ) -> Option<usize> {
        let (width, _, value) = self.textarea_metrics(id)?;
        let caret = floor_boundary(&value, self.caret.min(value.len()));
        let cursor = self.text.caret_rect(self.key_of(id), caret, Some(width))?;
        // Keep the column from where a run of Up/Down started, so passing a
        // shorter line does not pull the caret left for the rest of the run.
        let x = self
            .vertical_goal
            .as_ref()
            .filter(|(goal_id, goal_caret, _, goal_value)| {
                goal_id == id && *goal_caret == caret && *goal_value == value
            })
            .map_or(cursor.x0 as f32, |(_, _, x, _)| *x);
        let y = match page {
            Some(page) => (((cursor.y0 + cursor.y1) * 0.5) as f32 + direction * page).max(0.0),
            None if direction < 0.0 => (cursor.y0 as f32 - 1.0).max(0.0),
            None => cursor.y1 as f32 + 1.0,
        };
        let next = self.text.index_at(self.key_of(id), x, y, Some(width))?;
        let next = floor_boundary(&value, next.min(value.len()));
        self.vertical_goal = Some((id.to_string(), next, x, value));
        Some(next)
    }

    /// Page Up/Down in a text area: the caret goes a page up or down at its column and the text
    /// scrolls a page with it; from the first or last line it goes to the start or the end.
    fn textarea_page(&mut self, id: &str, direction: f32) -> Option<usize> {
        let entry = self.entries.get(id)?;
        let page = key_scroll::page_step(textarea_viewport(&entry.node, entry.rect).1);
        let end = entry.node.extra().value.as_deref().map_or(0, str::len);
        let caret = self.caret;
        let next = self.textarea_vertical_index(id, direction, Some(page as f32))?;
        let next = match next {
            next if next != caret => next,
            _ if direction < 0.0 => 0,
            _ => end,
        };
        let entry = self.entries.get_mut(id)?;
        entry.scroll = (entry.scroll + f64::from(direction) * page).clamp(0.0, entry.scroll_max);
        Some(next)
    }

    fn textarea_visual_edge(&mut self, id: &str, end: bool) -> Option<usize> {
        let (width, _, value) = self.textarea_metrics(id)?;
        let caret = floor_boundary(&value, self.caret.min(value.len()));
        let cursor = self.text.caret_rect(self.key_of(id), caret, Some(width))?;
        // A line kept whole may reach past the box on either side: its ends are wherever it ends.
        let (left, right) = if crate::text::field_nowrap(&self.entries[id].node) {
            (f32::MIN, f32::MAX)
        } else {
            (0.0, width)
        };
        let x = if end { right } else { left };
        let y = ((cursor.y0 + cursor.y1) * 0.5) as f32;
        let next = self.text.index_at(self.key_of(id), x, y, Some(width))?;
        Some(floor_boundary(&value, next.min(value.len())))
    }

    fn ensure_focused_textarea_caret_visible(&mut self) {
        let Some(id) = self.focused.clone() else {
            return;
        };
        let Some((width, viewport_height, _)) = self.textarea_metrics(&id) else {
            return;
        };
        let Some(layout) = self.prepare_edit_layout(&id) else {
            return;
        };
        let display_index = input_display_index(&layout.node, &layout.value, layout.caret);
        let Some(cursor) = self
            .text
            .caret_rect(layout.node.key, display_index, Some(width))
        else {
            return;
        };
        let (_, content_height) = self.text.measure(layout.node.key, Some(width));
        let nowrap = crate::text::field_nowrap(&layout.node)
            .then(|| textarea_line_extent(&mut self.text, layout.node.key, width));
        let entry = self.entries.get_mut(&id).unwrap();
        entry.scroll_max = (f64::from(content_height) - viewport_height).max(0.0);
        let next = if cursor.y0 < entry.scroll {
            cursor.y0
        } else if cursor.y1 > entry.scroll + viewport_height {
            cursor.y1 - viewport_height
        } else {
            entry.scroll
        };
        entry.scroll = next.clamp(0.0, entry.scroll_max);
        if let Some((low, high)) = nowrap {
            // As an `Input`'s line: just enough to show the caret, one pixel wide.
            let width = f64::from(width);
            entry.set_scroll_origin_x(low);
            entry.scroll_max_x = (high - low - width).max(0.0);
            let shown = entry.scroll_x + low;
            let next = if cursor.x0 < shown {
                cursor.x0
            } else if cursor.x0 + 1.0 > shown + width {
                cursor.x0 + 1.0 - width
            } else {
                shown
            };
            entry.scroll_x = (next - low).clamp(0.0, entry.scroll_max_x);
        }
    }

    pub fn snapshots(&self) -> Vec<crate::event::NodeSnapshot> {
        let mut result = vec![];
        self.snapshot_node(&self.root, Vec2::ZERO, Vec2::ZERO, &mut result);
        result
    }
    fn virtual_list_anchor_snapshot(&self, id: &str) -> Option<crate::event::VirtualListAnchor> {
        let list = self.entries.get(id)?;
        let metadata = list.node.extra().virtual_list.as_ref()?;
        let rows = self.virtual_rows(id)?;
        let top = list.rect.y0 + list.scroll;
        let (offset, (key, row_id)) = rows.iter().enumerate().find(|(_, (_, row_id))| {
            self.entries
                .get(row_id)
                .is_some_and(|row| row.rect.height() > 0.0 && row.rect.y1 > top + 1e-6)
        })?;
        let row = self.entries.get(row_id)?;
        Some(crate::event::VirtualListAnchor {
            index: metadata.window_start + offset,
            key: key.clone(),
            offset: (top - row.rect.y0).max(0.0),
        })
    }
    /// `shift`: how far the `layout` tracks of its ancestors move it from its laid-out box.
    fn snapshot_node(
        &self,
        id: &str,
        offset: Vec2,
        shift: Vec2,
        out: &mut Vec<crate::event::NodeSnapshot>,
    ) {
        let e = &self.entries[id];
        let virtual_list_anchor = self.virtual_list_anchor_snapshot(id);
        let shift = shift + Self::layout_shift(e).unwrap_or(Vec2::ZERO);
        let animated_box = (shift != Vec2::ZERO || e.motion("layout").is_some()).then(|| {
            let painted = Self::painted_rect(e) + (shift - offset);
            crate::event::Rect {
                height: painted.height(),
                width: painted.width(),
                x: painted.x0,
                y: painted.y0,
            }
        });
        out.push(crate::event::NodeSnapshot {
            animated_box,
            control: e.node.extra().control.as_deref().cloned(),
            height: e.rect.height(),
            id: id.to_string(),
            kind: e.node.kind.to_string(),
            scroll: e.scroll,
            scroll_max: e.scroll_max,
            scroll_max_x: e.scroll_max_x,
            scroll_max_y: e.scroll_max,
            scroll_x: e.scroll_x - rtl_scroll_shift(e),
            scroll_y: e.scroll,
            text: e.node.display_text(),
            virtual_list_anchor,
            width: e.rect.width(),
            x: e.rect.x0 - offset.x,
            y: e.rect.y0 - offset.y,
        });
        for child in &e.children {
            self.snapshot_node(
                self.entries.id(*child),
                offset + Vec2::new(e.scroll_x, e.scroll) - self.sticky_shift(*child),
                shift,
                out,
            );
        }
    }
    pub fn layout_node_count(&self) -> usize {
        self.layout.total_node_count()
    }
    /// What `layout` answers for `ids`, as the JSON hosts get it.
    #[cfg(test)]
    pub(crate) fn layout_boxes_json(&self, ids: &[String]) -> serde_json::Map<String, Value> {
        serde_json::from_value(serde_json::to_value(self.layout_boxes(ids)).unwrap()).unwrap()
    }
    /// What `layout` with `detail` answers for `ids`, as the JSON hosts get it.
    #[cfg(test)]
    pub(crate) fn layout_details_json(&mut self, ids: &[String]) -> serde_json::Map<String, Value> {
        let boxes = self.layout_details(ids);
        serde_json::from_value(serde_json::to_value(boxes).unwrap()).unwrap()
    }
    /// The nodes `inspect` reports, as the JSON hosts get them.
    #[cfg(test)]
    pub(crate) fn snapshots_json(&self) -> Vec<Value> {
        self.snapshots()
            .iter()
            .map(|snapshot| serde_json::to_value(snapshot).unwrap())
            .collect()
    }
    /// The edit menu `inspect` reports, as the JSON hosts get it (`null`: none open).
    #[cfg(test)]
    pub(crate) fn edit_menu_snapshot_json(&mut self) -> Value {
        serde_json::to_value(self.edit_menu_snapshot()).unwrap()
    }
    /// The popup menu `inspect` reports, as the JSON hosts get it (`null`: none open).
    #[cfg(test)]
    pub(crate) fn popup_menu_snapshot_json(&mut self) -> Value {
        serde_json::to_value(self.popup_menu_snapshot()).unwrap()
    }
    /// The touch selection `inspect` reports, as the JSON hosts get it (`null`: none shown).
    #[cfg(test)]
    pub(crate) fn touch_selection_snapshot_json(&mut self) -> Value {
        serde_json::to_value(self.touch_selection_snapshot()).unwrap()
    }
    #[cfg(test)]
    pub(crate) fn svg_cache_len(&self) -> usize {
        self.svgs.len()
    }
    #[cfg(test)]
    pub(crate) fn svg_cache_scene(&self, id: &str) -> Option<crate::svg::SvgScene> {
        self.svgs.get(id).cloned()
    }
    #[cfg(test)]
    pub(crate) fn resolved_visual_string(&self, id: &str, key: &str, fallback: &str) -> String {
        let entry = &self.entries[id];
        let state = self.visual_state_for(id, &entry.node);
        let key = StyleKey::from_name(key).expect("a style key");
        visual_value(&entry.node, key, state)
            .text()
            .map_or_else(|| fallback.to_string(), std::borrow::Cow::into_owned)
    }
    #[cfg(test)]
    pub(crate) fn resolved_visual_number(&self, id: &str, key: &str, fallback: f32) -> f32 {
        let entry = &self.entries[id];
        let state = self.visual_state_for(id, &entry.node);
        let key = StyleKey::from_name(key).expect("a style key");
        visual_number(&entry.node, key, fallback, state)
    }
}

fn floor_boundary(value: &str, position: usize) -> usize {
    value
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain(std::iter::once(value.len()))
        .take_while(|i| *i <= position)
        .last()
        .unwrap_or(0)
}
fn floor_char_boundary(value: &str, position: usize) -> usize {
    let mut position = position.min(value.len());
    while position > 0 && !value.is_char_boundary(position) {
        position -= 1;
    }
    position
}
/// The character under a point whose nearest caret is at `index`: the one before it when the
/// point is over that one (`upstream`, `Text::hit_at`), else the one at it.
fn character_under(value: &str, index: usize, upstream: bool) -> usize {
    let index = floor_char_boundary(value, index);
    if upstream {
        value[..index]
            .char_indices()
            .next_back()
            .map_or(0, |(at, _)| at)
    } else {
        index
    }
}
fn previous_boundary(value: &str, position: usize) -> usize {
    value
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|i| *i < position)
        .last()
        .unwrap_or(0)
}
/// Start of the word at or before `position`, skipping whitespace first
/// (Ctrl+Left / Ctrl+Backspace). Uses Unicode word boundaries (UAX #29).
pub(crate) fn previous_word_boundary(value: &str, position: usize) -> usize {
    value
        .split_word_bound_indices()
        .rev()
        .find(|(start, word)| *start < position && !word.trim().is_empty())
        .map(|(start, _)| start)
        .unwrap_or(0)
}
/// End of the word at or after `position`, skipping whitespace first
/// (Ctrl+Right / Ctrl+Delete).
pub(crate) fn next_word_boundary(value: &str, position: usize) -> usize {
    value
        .split_word_bound_indices()
        .map(|(start, word)| (start + word.len(), word))
        .find(|(end, word)| *end > position && !word.trim().is_empty())
        .map_or(value.len(), |(end, _)| end)
}
fn next_boundary(value: &str, position: usize) -> usize {
    value
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .find(|i| *i > position)
        .unwrap_or(value.len())
}

pub fn color(hex: &str) -> Color {
    let hex = hex.trim_start_matches('#');
    let number = u32::from_str_radix(hex, 16).unwrap_or(0);
    if hex.len() == 8 {
        Color::from_rgba8(
            (number >> 24) as u8,
            (number >> 16) as u8,
            (number >> 8) as u8,
            number as u8,
        )
    } else {
        Color::from_rgb8((number >> 16) as u8, (number >> 8) as u8, number as u8)
    }
}

/// A typed colour (an exact `#rrggbb` / `#rrggbbaa`) as `color` reads its hex.
#[inline]
pub(crate) fn rgba_color(rgba: tarve_style::Rgba) -> Color {
    if rgba.a == 255 {
        Color::from_rgb8(rgba.r, rgba.g, rgba.b)
    } else {
        Color::from_rgba8(rgba.r, rgba.g, rgba.b, rgba.a)
    }
}

/// A colour value's colour, as `color` reads its string; `None` for a value that is no string.
#[inline]
pub(crate) fn string_color(value: View<'_>) -> Option<Color> {
    match value.as_rgba() {
        Some(rgba) => Some(rgba_color(rgba)),
        None => value.text().map(|text| color(&text)),
    }
}

/// `string_color`, `fallback`'s colour for a value that is no string.
#[inline]
pub(crate) fn style_color(value: View<'_>, fallback: &str) -> Color {
    string_color(value).unwrap_or_else(|| color(fallback))
}

/// `key`'s colour in the node's own style, `fallback`'s when it holds no string.
#[inline]
pub(crate) fn node_color(node: &Node, key: StyleKey, fallback: &str) -> Color {
    style_color(node.style.at(key), fallback)
}

/// `key`'s colour when the node's own style sets a string there that is not empty.
pub(crate) fn optional_color(node: &Node, key: StyleKey) -> Option<Color> {
    let value = node.style.at(key);
    if value.as_str().is_some_and(str::is_empty) {
        return None;
    }
    string_color(value)
}

/// A node's `background` when it is a hex colour, as it was written.
pub(crate) fn hex_background(node: &Node) -> Option<std::borrow::Cow<'_, str>> {
    node.style
        .at(StyleKey::Background)
        .text()
        .filter(|background| background.starts_with('#'))
}

/// `textShadow: { x, y, blur, color }` as (dx, dy, blur, colour). `blur` is
/// the CSS blur radius (sigma = blur / 2); 0 paints a solid offset copy.
fn text_shadow(node: &Node, state: VisualState) -> Option<(f64, f64, f64, Color)> {
    let shadow = visual_value(node, StyleKey::TextShadow, state);
    if !shadow.is_object() {
        return None;
    }
    let number = |key: &str| shadow.get(key).as_f64().unwrap_or(0.0);
    let colour = string_color(shadow.field("color")?)?;
    Some((number("x"), number("y"), number("blur").max(0.0), colour))
}

struct BoxShadow {
    x: f64,
    y: f64,
    blur: f64,
    spread: f64,
    color: Color,
    inset: bool,
}

/// `boxShadow` as one object or a list; the first entry paints on top, as in CSS.
fn box_shadows(node: &Node, state: VisualState) -> Vec<BoxShadow> {
    box_shadows_of(node, StyleKey::BoxShadow, state)
}

/// A shadow list in `boxShadow`'s shape under `key` (`boxShadow`, a slider's `thumbShadow`).
fn box_shadows_of(node: &Node, key: StyleKey, state: VisualState) -> Vec<BoxShadow> {
    let value = visual_value(node, key, state);
    let shadow = |entry: View<'_>| {
        if !entry.is_object() {
            return None;
        }
        let number = |key: &str| entry.get(key).as_f64().unwrap_or(0.0);
        Some(BoxShadow {
            x: number("x"),
            y: number("y"),
            blur: number("blur").max(0.0),
            spread: number("spread"),
            color: string_color(entry.field("color")?)?,
            inset: entry.get("inset").as_bool().unwrap_or(false),
        })
    };
    match value.as_array() {
        Some(items) => items.filter_map(shadow).collect(),
        None => shadow(value).into_iter().collect(),
    }
}

/// How far past its box `node` laid out at `rect` paints (`positions` widens its bounds by
/// that), and whether it clips what it holds.
fn paint_reach(node: &Node, rect: BoxRect) -> (f64, bool) {
    let clips = clips_overflow(node);
    // A blurred box paints three standard deviations past its edge.
    // Text paints past its box (accents over capitals, descenders under a tight line-height).
    let ink = if matches!(node.kind, NodeKind::Text | NodeKind::Markdown) && !clips {
        f64::from(node.font_size(14.0))
    } else {
        0.0
    };
    // A slider's thumb (and its shadow) may reach past the box.
    let thumb = if node.kind == NodeKind::Slider {
        slider::slider_overflow(node, rect)
    } else {
        0.0
    };
    // A state's filter (`hover`, `focus`, …) may blur more than its own.
    let blur = if style_sets_anywhere(node, StyleKey::Filter) {
        crate::protocol::schema::STATE_STYLE_KEYS
            .iter()
            .filter_map(|state| {
                node.style
                    .get(*state)?
                    .as_style()?
                    .field_of(StyleKey::Filter)
            })
            .chain(node.style.field_of(StyleKey::Filter))
            .map(filter_blur)
            .fold(0.0, f64::max)
    } else {
        0.0
    };
    (3.0 + blur * 3.0 + ink + thumb, clips)
}

/// Whether `positions` places `next` otherwise than `previous`, at the same layout (`rect`):
/// how far it paints and what it clips, how it scrolls and follows its end, where a popup sits.
fn places_otherwise(previous: &Node, next: &Node, rect: BoxRect) -> bool {
    previous.kind != next.kind
        || previous.portal != next.portal
        || previous.dismiss_on_outside != next.dismiss_on_outside
        || previous.follow_tail != next.follow_tail
        || previous.scroll_orientation != next.scroll_orientation
        || previous.extra().virtual_list.is_some() != next.extra().virtual_list.is_some()
        || previous.extra().show_line_numbers != next.extra().show_line_numbers
        || paint_reach(previous, rect) != paint_reach(next, rect)
}

/// The blur of a `filter`: CSS `filter: blur(r)`, `r` the gaussian standard deviation in px
/// (blurs one after another blur as one whose variance is theirs added).
fn filter_blur(filter: View<'_>) -> f64 {
    if filter.is_null() {
        return 0.0;
    }
    filter_steps(filter, 1.0, || Color::TRANSPARENT)
        .iter()
        .map(|step| match step {
            crate::paint::FilterStep::Blur(sigma) => sigma * sigma,
            _ => 0.0,
        })
        .sum::<f64>()
        .sqrt()
}

/// CSS blur radius is twice the gaussian standard deviation.
fn shadow_sigma(blur: f64) -> f64 {
    blur / 2.0
}

fn paint_outer_shadow<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    rect: BoxRect,
    radius: f64,
    shape: RoundedRect,
    shadow: &BoxShadow,
) {
    let spread = shadow.spread;
    let casting = BoxRect::new(
        rect.x0 + shadow.x - spread,
        rect.y0 + shadow.y - spread,
        rect.x1 + shadow.x + spread,
        rect.y1 + shadow.y + spread,
    );
    if casting.width() <= 0.0 || casting.height() <= 0.0 {
        return;
    }
    let casting_radius = if radius > 0.0 {
        (radius + spread).max(0.0)
    } else {
        0.0
    };
    let sigma = shadow_sigma(shadow.blur);
    let area = casting
        .inflate(sigma * 3.0 + 1.0, sigma * 3.0 + 1.0)
        .union(rect);
    // An outer shadow is never visible through its own box, even when the
    // background is translucent: it covers the area minus the border box.
    if sigma >= 0.01 {
        target.outer_box_shadow(
            transform,
            area,
            casting,
            shadow.color,
            casting_radius,
            sigma,
            &shape,
        );
        return;
    }
    let mut outside = vello::kurbo::Shape::to_path(&area, 0.1);
    outside.extend(vello::kurbo::Shape::to_path(&shape, 0.1));
    target.push_clip(Fill::EvenOdd, transform, &outside);
    target.fill(
        Fill::NonZero,
        transform,
        shadow.color,
        &RoundedRect::from_rect(casting, casting_radius),
    );
    target.pop_layer();
}

/// Paints inside the padding box; the caller has already clipped to it.
fn paint_inset_shadow<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    padding_box: BoxRect,
    radius: f64,
    shadow: &BoxShadow,
) {
    let spread = shadow.spread;
    let hole = BoxRect::new(
        padding_box.x0 + shadow.x + spread,
        padding_box.y0 + shadow.y + spread,
        padding_box.x1 + shadow.x - spread,
        padding_box.y1 + shadow.y - spread,
    );
    if hole.width() <= 0.0 || hole.height() <= 0.0 {
        target.fill(Fill::NonZero, transform, shadow.color, &padding_box);
        return;
    }
    let hole_radius = (radius - spread).max(0.0);
    let sigma = shadow_sigma(shadow.blur);
    if sigma < 0.01 {
        target.sharp_inset_shadow(transform, padding_box, hole, shadow.color, hole_radius);
    } else {
        target.box_shadow(
            transform,
            padding_box,
            hole,
            shadow.color,
            hole_radius,
            sigma,
            true,
        );
    }
}

struct Outline<'a> {
    width: f64,
    offset: f64,
    radius_override: Option<f64>,
    color: Color,
    style: &'a str,
}

fn paint_outline<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    rect: BoxRect,
    base_radius: f64,
    outline: Outline<'_>,
) {
    let Outline {
        width,
        offset,
        radius_override,
        color: outline_color,
        style: outline_style,
    } = outline;
    if width <= 0.0 || matches!(outline_style, "none" | "hidden") {
        return;
    }
    match outline_style {
        "dashed" => {
            let Some(ring) = outline_ring(
                rect,
                base_radius,
                width,
                offset,
                radius_override,
                width,
                offset,
            ) else {
                return;
            };
            let (dash, gap) = css_dash(width);
            if ring.radii().as_single_radius() == Some(0.0) {
                paint_dashed_sides(target, transform, ring.rect(), width, outline_color);
            } else {
                target.stroke(
                    &css_stroke(width).with_dashes(0.0, [dash, gap]),
                    transform,
                    outline_color,
                    &ring,
                );
            }
        }
        "dotted" => paint_outline_stroke(
            target,
            transform,
            rect,
            base_radius,
            width,
            offset,
            radius_override,
            outline_color,
            Stroke::new(width)
                .with_caps(Cap::Round)
                .with_dashes(0.0, [0.01, width * 2.0]),
            width,
            offset,
        ),
        "double" => {
            let band = width / 3.0;
            paint_outline_stroke(
                target,
                transform,
                rect,
                base_radius,
                band,
                offset,
                radius_override,
                outline_color,
                css_stroke(band),
                width,
                offset,
            );
            paint_outline_stroke(
                target,
                transform,
                rect,
                base_radius,
                band,
                offset + band * 2.0,
                radius_override,
                outline_color,
                css_stroke(band),
                width,
                offset,
            );
        }
        "inset" | "outset" => {
            let light = shade(outline_color, 0.35);
            let dark = shade(outline_color, -0.35);
            let top_left = if outline_style == "inset" {
                dark
            } else {
                light
            };
            let bottom_right = if outline_style == "inset" {
                light
            } else {
                dark
            };
            paint_directional_outline(
                target,
                transform,
                rect,
                base_radius,
                width,
                offset,
                radius_override,
                top_left,
                bottom_right,
                width,
                offset,
            );
        }
        "groove" | "ridge" => {
            let light = shade(outline_color, 0.35);
            let dark = shade(outline_color, -0.35);
            let band = width / 2.0;
            let outer_is_inset = outline_style == "groove";
            let (outer_tl, outer_br) = if outer_is_inset {
                (dark, light)
            } else {
                (light, dark)
            };
            let (inner_tl, inner_br) = if outer_is_inset {
                (light, dark)
            } else {
                (dark, light)
            };
            paint_directional_outline(
                target,
                transform,
                rect,
                base_radius,
                band,
                offset,
                radius_override,
                inner_tl,
                inner_br,
                width,
                offset,
            );
            paint_directional_outline(
                target,
                transform,
                rect,
                base_radius,
                band,
                offset + band,
                radius_override,
                outer_tl,
                outer_br,
                width,
                offset,
            );
        }
        _ => paint_outline_stroke(
            target,
            transform,
            rect,
            base_radius,
            width,
            offset,
            radius_override,
            outline_color,
            css_stroke(width),
            width,
            offset,
        ),
    }
}

/// A CSS border or outline stroke: mitred corners and butt ends, as browsers paint them
/// (kurbo's default round join rounds a square box's outer corners).
fn css_stroke(width: f64) -> Stroke {
    Stroke::new(width)
        .with_join(Join::Miter)
        .with_caps(Cap::Butt)
}

/// Chrome's dash and gap for a dashed line `width` thick (StrokeData's DashLengthRatio and
/// DashGapRatio): 2:1 from 3px up, 3:2 below.
fn css_dash(width: f64) -> (f64, f64) {
    if width >= 3.0 {
        (width * 2.0, width)
    } else {
        (width * 3.0, width * 2.0)
    }
}

/// Chrome's SelectBestDashGap for an open line: the gap closest to `gap` that fits whole
/// dashes from one end to the other, so both ends (the box corners) are dashes.
fn best_dash_gap(length: f64, dash: f64, gap: f64) -> f64 {
    let fewer = ((length + gap) / (dash + gap)).floor().max(1.0);
    let more = fewer + 1.0;
    let fewer_gap = if fewer > 1.0 {
        (length - fewer * dash) / (fewer - 1.0)
    } else {
        gap
    };
    let more_gap = (length - more * dash) / (more - 1.0);
    if more_gap <= 0.0 || (fewer_gap - gap).abs() < (more_gap - gap).abs() {
        fewer_gap
    } else {
        more_gap
    }
}

/// A dashed square border or outline as Chrome paints one: each side a line from outer
/// corner to outer corner, its gaps fitted so it starts and ends with a dash.
/// `ring` is the rect the stroke is centred on.
fn paint_dashed_sides<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    ring: BoxRect,
    width: f64,
    line_color: Color,
) {
    let half = width / 2.0;
    let (dash, gap) = css_dash(width);
    for line in [
        Line::new((ring.x0 - half, ring.y0), (ring.x1 + half, ring.y0)),
        Line::new((ring.x1, ring.y0 - half), (ring.x1, ring.y1 + half)),
        Line::new((ring.x1 + half, ring.y1), (ring.x0 - half, ring.y1)),
        Line::new((ring.x0, ring.y1 + half), (ring.x0, ring.y0 - half)),
    ] {
        let length = line.p0.distance(line.p1);
        let stroke = if dash >= length {
            css_stroke(width)
        } else {
            css_stroke(width).with_dashes(0.0, [dash, best_dash_gap(length, dash, gap)])
        };
        target.stroke(&stroke, transform, line_color, &line);
    }
}

/// `borderColors` ({top, right, bottom, left}, from CSS `border-top-color` and kin) over
/// the box's `borderColor`; None when every side has the same colour.
fn side_colors(value: View<'_>, fallback: Color) -> Option<[Color; 4]> {
    if !value.is_object() {
        return None;
    }
    let sides = ["top", "right", "bottom", "left"]
        .map(|side| string_color(value.get(side)).unwrap_or(fallback));
    sides.iter().any(|side| *side != sides[0]).then_some(sides)
}

/// A solid border whose sides differ in colour: each side's share of the ring. As in CSS, sides
/// meet along the line from each outer corner through its inner corner, and that line runs on
/// into the box until it meets a neighbour's: on a round box (a CSS spinner, `border-radius: 50%`)
/// the ring lies far inside the corners, so a side's share is the whole quarter, not a strip.
fn paint_side_coloured_border<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    shape: &RoundedRect,
    border: [f64; 4],
    sides: [Color; 4],
) {
    use vello::kurbo::Point;
    let outer = shape.rect();
    let centre = outer.center();
    let [top, right, bottom, left] = border;
    // Corners clockwise from top-left, each with its join direction (outer corner → inner corner).
    let corners = [
        (Point::new(outer.x0, outer.y0), Vec2::new(left, top)),
        (Point::new(outer.x1, outer.y0), Vec2::new(-right, top)),
        (Point::new(outer.x1, outer.y1), Vec2::new(-right, -bottom)),
        (Point::new(outer.x0, outer.y1), Vec2::new(left, -bottom)),
    ]
    .map(|(corner, direction)| {
        // Two open sides: no join, split towards the centre.
        let direction = if direction.hypot() < 1e-6 {
            centre - corner
        } else {
            direction
        };
        (corner, direction)
    });
    // Where the rays from corners `a` and `b` meet, as a distance along `a`'s ray.
    let meet = |a: usize, b: usize| -> Option<(f64, Point)> {
        let ((p, d), (q, e)) = (corners[a], corners[b]);
        let cross = d.cross(e);
        if cross.abs() < 1e-9 {
            return None;
        }
        let s = (q - p).cross(e) / cross;
        (s > 0.0).then(|| (s, p + d * s))
    };
    // A wide box: the left and right shares are triangles, the top and bottom ones meet between them.
    let left_apex = meet(0, 3);
    let top_apex = meet(0, 1);
    let wide = match (left_apex, top_apex) {
        (Some((sl, _)), Some((st, _))) => sl <= st,
        (Some(_), None) => true,
        _ => false,
    };
    let regions: [Vec<Point>; 4] = if wide {
        let q = left_apex.map_or(centre, |(_, point)| point);
        let r = meet(1, 2).map_or(centre, |(_, point)| point);
        let [tl, tr, br, bl] = corners.map(|(corner, _)| corner);
        [
            vec![tl, tr, r, q],
            vec![tr, br, r],
            vec![br, bl, q, r],
            vec![bl, tl, q],
        ]
    } else {
        let p = top_apex.map_or(centre, |(_, point)| point);
        let p2 = meet(2, 3).map_or(centre, |(_, point)| point);
        let [tl, tr, br, bl] = corners.map(|(corner, _)| corner);
        [
            vec![tl, tr, p],
            vec![tr, br, p2, p],
            vec![br, bl, p2],
            vec![bl, tl, p, p2],
        ]
    };
    for (index, (side_color, region)) in sides.into_iter().zip(regions).enumerate() {
        if border[index] <= 0.0 {
            continue;
        }
        let mut wedge = vello::kurbo::BezPath::new();
        wedge.move_to(region[0]);
        for point in &region[1..] {
            wedge.line_to(*point);
        }
        wedge.close_path();
        target.push_clip(Fill::NonZero, transform, &wedge);
        target.fill_ring(transform, shape, border, side_color);
        target.pop_layer();
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_outline_stroke<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    rect: BoxRect,
    base_radius: f64,
    band_width: f64,
    band_offset: f64,
    radius_override: Option<f64>,
    outline_color: Color,
    stroke: Stroke,
    total_width: f64,
    total_offset: f64,
) {
    if let Some(ring) = outline_ring(
        rect,
        base_radius,
        band_width,
        band_offset,
        radius_override,
        total_width,
        total_offset,
    ) {
        target.stroke(&stroke, transform, outline_color, &ring);
    }
}

/// The rounded rect whose stroke paints one outline band.
fn outline_ring(
    rect: BoxRect,
    base_radius: f64,
    band_width: f64,
    band_offset: f64,
    radius_override: Option<f64>,
    total_width: f64,
    total_offset: f64,
) -> Option<RoundedRect> {
    if band_width <= 0.0 {
        return None;
    }
    let max_inset = (rect.width().min(rect.height()) / 2.0 - 0.01).max(0.0);
    let expansion = (band_offset + band_width / 2.0).max(-max_inset);
    let outline_rect = BoxRect::new(
        rect.x0 - expansion,
        rect.y0 - expansion,
        rect.x1 + expansion,
        rect.y1 + expansion,
    );
    let base_expansion = total_offset + total_width / 2.0;
    let outline_radius = radius_override
        .map(|radius| radius + expansion - base_expansion)
        // CSS: an outline follows the border radius out by its offset; a square box keeps square corners.
        .unwrap_or(if base_radius > 0.0 {
            base_radius + expansion
        } else {
            0.0
        })
        .max(0.0);
    Some(RoundedRect::from_rect(outline_rect, outline_radius))
}

/// Dashed, dotted and double borders painted with a gradient: the style's
/// strokes become one clip path (expanded once on the CPU) over a single
/// gradient fill, so dashes sample the gradient where they sit.
fn paint_gradient_styled_border<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    rect: BoxRect,
    radius: f64,
    width: f64,
    style: &str,
    gradient: &PaintGradient,
) -> bool {
    let bands: Vec<(f64, f64, Stroke)> = match style {
        "dashed" => vec![(width, -width, {
            let (dash, gap) = css_dash(width);
            css_stroke(width).with_dashes(0.0, [dash, gap])
        })],
        "dotted" => vec![(
            width,
            -width,
            Stroke::new(width)
                .with_caps(Cap::Round)
                .with_dashes(0.0, [0.01, width * 2.0]),
        )],
        "double" => {
            let band = width / 3.0;
            vec![
                (band, -width, css_stroke(band)),
                (band, -width + band * 2.0, css_stroke(band)),
            ]
        }
        _ => return false,
    };
    let mut clip = vello::kurbo::BezPath::new();
    for (band, offset, stroke) in bands {
        if let Some(ring) = outline_ring(rect, radius, band, offset, None, width, -width) {
            let outline = vello::kurbo::stroke(
                vello::kurbo::Shape::path_elements(&ring, 0.1),
                &stroke,
                &vello::kurbo::StrokeOpts::default(),
                0.1,
            );
            clip.extend(outline);
        }
    }
    target.push_clip(Fill::NonZero, transform, &clip);
    target.fill_gradient(transform, gradient, &rect);
    target.pop_layer();
    true
}

#[allow(clippy::too_many_arguments)]
fn paint_directional_outline<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    rect: BoxRect,
    base_radius: f64,
    band_width: f64,
    band_offset: f64,
    radius_override: Option<f64>,
    top_left_color: Color,
    bottom_right_color: Color,
    total_width: f64,
    total_offset: f64,
) {
    paint_outline_stroke(
        target,
        transform,
        rect,
        base_radius,
        band_width,
        band_offset,
        radius_override,
        bottom_right_color,
        css_stroke(band_width),
        total_width,
        total_offset,
    );

    let outer = (band_offset + band_width).max(0.0);
    let clip_rect = BoxRect::new(
        rect.x0 - outer,
        rect.y0 - outer,
        rect.x1 + outer,
        rect.y1 + outer,
    );
    let center_x = (rect.x0 + rect.x1) / 2.0;
    let center_y = (rect.y0 + rect.y1) / 2.0;
    for clip in [
        BoxRect::new(clip_rect.x0, clip_rect.y0, clip_rect.x1, center_y),
        BoxRect::new(clip_rect.x0, clip_rect.y0, center_x, clip_rect.y1),
    ] {
        target.push_clip(Fill::NonZero, transform, &clip);
        paint_outline_stroke(
            target,
            transform,
            rect,
            base_radius,
            band_width,
            band_offset,
            radius_override,
            top_left_color,
            css_stroke(band_width),
            total_width,
            total_offset,
        );
        target.pop_layer();
    }
}

fn shade(colour: Color, amount: f64) -> Color {
    let [r, g, b, a] = colour.to_rgba8().to_u8_array();
    let adjust = |channel: u8| -> u8 {
        if amount >= 0.0 {
            (channel as f64 + (255.0 - channel as f64) * amount.clamp(0.0, 1.0)).round() as u8
        } else {
            (channel as f64 * (1.0 + amount.clamp(-1.0, 0.0))).round() as u8
        }
    };
    Color::from_rgba8(adjust(r), adjust(g), adjust(b), a)
}
fn align_keyword(value: &str) -> Option<AlignItems> {
    Some(match value {
        "start" => AlignItems::START,
        "flex-start" => AlignItems::FLEX_START,
        "center" => AlignItems::CENTER,
        "end" => AlignItems::END,
        "flex-end" => AlignItems::FLEX_END,
        "stretch" => AlignItems::STRETCH,
        "baseline" => AlignItems::BASELINE,
        _ => return None,
    })
}

fn content_keyword(value: &str) -> Option<AlignContent> {
    Some(match value {
        "start" => AlignContent::START,
        "flex-start" => AlignContent::FLEX_START,
        "center" => AlignContent::CENTER,
        "end" => AlignContent::END,
        "flex-end" => AlignContent::FLEX_END,
        "stretch" => AlignContent::STRETCH,
        "between" => AlignContent::SPACE_BETWEEN,
        "around" => AlignContent::SPACE_AROUND,
        "evenly" => AlignContent::SPACE_EVENLY,
        _ => return None,
    })
}

/// A length as layout takes it: `(px, false)` for a number, `(fraction, true)` for `"N%"`;
/// `None` (auto) for anything else.
fn layout_length(v: View<'_>) -> Option<(f32, bool)> {
    if let Some(n) = v.as_f64() {
        return Some((n as f32, false));
    }
    let percent = match v.value() {
        Some(&StyleValue::Length(percent, tarve_style::Unit::Percent)) => percent as f32,
        _ => v.as_str()?.strip_suffix('%')?.parse::<f32>().ok()?,
    };
    Some((percent / 100.0, true))
}
fn dimension(v: View<'_>) -> Dimension {
    match layout_length(v) {
        Some((n, false)) => length(n),
        Some((fraction, true)) => percent(fraction),
        None => auto(),
    }
}
/// One side of a `margin`: a number for every side, or an object naming sides; a missing side is 0.
fn margin_side(margin: View<'_>, side: &str) -> LengthPercentageAuto {
    let value = if margin.is_object() {
        margin.get(side)
    } else {
        margin
    };
    if value.is_null() {
        return length(0.0);
    }
    limit(value)
}
fn limit(v: View<'_>) -> LengthPercentageAuto {
    match layout_length(v) {
        Some((n, false)) => length(n),
        Some((fraction, true)) => percent(fraction),
        None => auto(),
    }
}
fn motion_dimension(entry: &Entry, key: StyleKey) -> Dimension {
    entry.motion(key.name()).map_or_else(
        || dimension(entry.node.style.at(key)),
        |track| length(track.current.first().copied().unwrap_or(0.0)),
    )
}
fn motion_limit(entry: &Entry, key: StyleKey) -> LengthPercentageAuto {
    entry.motion(key.name()).map_or_else(
        || limit(entry.node.style.at(key)),
        |track| length(track.current.first().copied().unwrap_or(0.0)),
    )
}
/// One side of `padding`: a percentage string (`"5%"`, on its own or per side) is of the
/// containing block's width; anything else is the resolved px value.
fn padding_side(node: &Node, side: &str, px: f32) -> LengthPercentage {
    let value = node.style.at(StyleKey::Padding);
    let raw = value.field(side).unwrap_or(value);
    let percent = match raw.value() {
        Some(&StyleValue::Length(percent, tarve_style::Unit::Percent)) => Some(percent as f32),
        _ => raw
            .as_str()
            .and_then(|text| text.trim().strip_suffix('%'))
            .and_then(|n| n.parse::<f32>().ok()),
    };
    match percent {
        Some(percent) => LengthPercentage::percent(percent / 100.0),
        None => LengthPercentage::length(px),
    }
}

/// `grid-auto-rows` / `-columns` track sizes (`30px`, `minmax(0, 1fr)`, `auto`).
fn auto_tracks(value: View<'_>) -> Vec<taffy::style::TrackSizingFunction> {
    let Some(text) = value.text() else {
        return value
            .as_f64()
            .map(|n| vec![length(n as f32)])
            .unwrap_or_default();
    };
    css_layout::css_track_list(&text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|component| match component {
            taffy::style::GridTemplateComponent::Single(track) => Some(track),
            _ => None,
        })
        .collect()
}

/// `path([nonzero | evenodd,] "<svg path data>")`.
pub(crate) fn parse_css_clip_path(value: &str) -> Option<(Fill, vello::kurbo::BezPath)> {
    let inner = value
        .trim()
        .strip_prefix("path(")?
        .strip_suffix(')')?
        .trim();
    let (fill, data) = match inner.split_once(',') {
        Some((rule, data)) if matches!(rule.trim(), "evenodd" | "nonzero") => (
            if rule.trim() == "evenodd" {
                Fill::EvenOdd
            } else {
                Fill::NonZero
            },
            data.trim(),
        ),
        _ => (Fill::NonZero, inner),
    };
    let data = data.trim_matches(|c| c == '"' || c == '\'');
    vello::kurbo::BezPath::from_svg(data)
        .ok()
        .map(|path| (fill, path))
}

/// `overflow: hidden | clip` (and scroll areas) clip their children.
/// The key a scroll container's content is retained under from frame to frame.
fn scroll_paint_key(id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    ("scroll", id).hash(&mut hasher);
    hasher.finish()
}

pub(crate) fn clips_overflow(node: &Node) -> bool {
    node.kind == "scroll"
        || matches!(
            node.string(StyleKey::Overflow, "visible"),
            "hidden" | "clip"
        )
}

/// CSS flex items: `flex` (a number is the shorthand `N 1 0`, a string any CSS
/// `flex` value), `grow`, `shrink` and `basis`, with CSS's automatic minimum
/// size. Set `minWidth: 0`/`minHeight: 0` to let an item shrink below its content.
/// Thumb thickness for CSS `scrollbar-width`: auto 4px, thin 3px, none 0 (no bar,
/// still scrollable by wheel, keys and touch).
fn scrollbar_width(node: &Node) -> f64 {
    match node.string(StyleKey::ScrollbarWidth, "auto") {
        "none" => 0.0,
        "thin" => 3.0,
        _ => 4.0,
    }
}

/// Where `new` differs from `old`, on char boundaries: the bytes both start with, and where
/// the bytes both end with begin in each.
fn edit_span(old: &str, new: &str) -> (usize, usize, usize) {
    // Compared a block at a time: every keystroke of a long text area scans it.
    const BLOCK: usize = 64;
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let limit = a.len().min(b.len());
    let mut prefix = 0;
    while prefix + BLOCK <= limit && a[prefix..prefix + BLOCK] == b[prefix..prefix + BLOCK] {
        prefix += BLOCK;
    }
    prefix += a[prefix..limit]
        .iter()
        .zip(&b[prefix..limit])
        .take_while(|(x, y)| x == y)
        .count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let room = limit - prefix;
    let mut suffix = 0;
    while suffix + BLOCK <= room
        && a[a.len() - suffix - BLOCK..a.len() - suffix]
            == b[b.len() - suffix - BLOCK..b.len() - suffix]
    {
        suffix += BLOCK;
    }
    suffix += a[..a.len() - suffix]
        .iter()
        .rev()
        .zip(b[..b.len() - suffix].iter().rev())
        .take(room - suffix)
        .take_while(|(x, y)| x == y)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    (prefix, old.len() - suffix, new.len() - suffix)
}

/// Moves styled runs across an edit from `old` to `new` (UTF-8 offsets), as a
/// rich editor does: text typed at a run's end joins that run, a replaced
/// selection takes the style of its first character, later runs shift.
pub(crate) fn shift_runs(runs: &mut Option<crate::protocol::TextRuns>, old: &str, new: &str) {
    let Some(items) = runs else {
        return;
    };
    if items.is_empty() || old == new {
        return;
    }
    let (prefix, old_end, new_end) = edit_span(old, new);
    let inserted_only = old_end == prefix;
    let shift = |p: usize| p + new_end - old_end;
    items.retain_mut(|run| {
        let (start, end) = (run.start, run.end);
        let start = if start < prefix || (start == prefix && (!inserted_only || start == 0)) {
            start
        } else if start < old_end {
            new_end
        } else {
            shift(start)
        };
        let end = if end < prefix || (end == prefix && !(inserted_only && end > 0)) {
            end
        } else if end < old_end {
            new_end
        } else {
            shift(end)
        };
        run.start = start;
        run.end = end;
        start < end
    });
}
