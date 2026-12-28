//! Phone services with one shape everywhere: vibration and haptic feedback, the screen
//! orientation lock, the system bars, the photo picker and reading the `content://` URIs it
//! returns. Android answers through android/system_ui.rs, android/media_picker.rs and
//! android/content.rs; `TARVE_DEVICE=fake` answers deterministically (device/fake.rs). Desktops
//! (Windows, Linux, macOS) have none of them for an app to drive: every request answers
//! `supported: false` with why.

use super::fake;
use crate::event::{BytesAnswer, Event, HapticAnswer, PickMediaAnswer, RequestAnswer};
#[cfg(any(target_os = "android", test))]
use crate::event::{Insets, SafeArea};
use crate::protocol::requests::{
    HapticFeedback, Orientation, PickMedia, ReadContent, SystemBars, Vibrate,
};
use crate::runtime::EventSink;

/// Android's `HapticFeedbackConstants`, by the names apps pass.
pub(crate) const HAPTIC_FEEDBACK: [(&str, i32); 19] = [
    ("longPress", 0),
    ("virtualKey", 1),
    ("keyboardTap", 3),
    ("clockTick", 4),
    ("contextClick", 6),
    ("keyboardRelease", 7),
    ("virtualKeyRelease", 8),
    ("textHandleMove", 9),
    ("gestureStart", 12),
    ("gestureEnd", 13),
    ("confirm", 16),
    ("reject", 17),
    ("toggleOn", 21),
    ("toggleOff", 22),
    ("gestureThresholdActivate", 23),
    ("gestureThresholdDeactivate", 24),
    ("dragStart", 25),
    ("segmentTick", 26),
    ("segmentFrequentTick", 27),
];

/// The Screen Orientation API's lock types as Android's `ActivityInfo.SCREEN_ORIENTATION_*`.
pub(crate) const ORIENTATIONS: [(&str, i32); 8] = [
    ("any", 10),
    ("natural", 5),
    ("portrait", 7),
    ("landscape", 6),
    ("portrait-primary", 1),
    ("portrait-secondary", 9),
    ("landscape-primary", 0),
    ("landscape-secondary", 8),
];
/// `SCREEN_ORIENTATION_UNSPECIFIED`: the system and the user decide again.
pub(crate) const UNLOCKED: i32 = -1;

pub(crate) fn haptic_constant(name: &str) -> Option<i32> {
    HAPTIC_FEEDBACK
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, constant)| *constant)
}

/// The requested orientation for a lock (None: unlocked).
pub(crate) fn orientation_constant(lock: Option<&str>) -> Result<i32, String> {
    let Some(lock) = lock else {
        return Ok(UNLOCKED);
    };
    ORIENTATIONS
        .iter()
        .find(|(known, _)| *known == lock)
        .map(|(_, constant)| *constant)
        .ok_or_else(|| format!("unknown orientation lock {lock}"))
}

/// A vibration pattern as `VibrationEffect.createWaveform` takes it: it starts with a pause, so
/// a 0 goes first. Each entry rounds up to whole milliseconds (Android takes no less than one to
/// vibrate); empty (or all zero) stops vibrating.
pub(crate) fn vibration_timings(pattern: &[f64]) -> Result<Vec<i64>, String> {
    if let Some(bad) = pattern
        .iter()
        .find(|ms| !ms.is_finite() || **ms < 0.0 || **ms > 4_294_967_295.0)
    {
        return Err(format!(
            "vibration pattern entries are milliseconds >= 0, not {bad}"
        ));
    }
    if pattern.iter().all(|ms| *ms == 0.0) {
        return Ok(Vec::new());
    }
    Ok(std::iter::once(0)
        .chain(pattern.iter().map(|ms| ms.ceil() as i64))
        .collect())
}

/// The bars as Java takes them: each bar -1 unchanged, 0 hidden, 1 shown; the behavior -1
/// unchanged, 0 default, 1 immersive sticky; the icons -1 unchanged, 0 auto, 1 light, 2 dark.
pub(crate) fn system_bars_request(request: &SystemBars) -> Result<[i32; 4], String> {
    let shown = |bar: Option<bool>| bar.map_or(-1, i32::from);
    let behavior = match request.behavior.as_deref() {
        None => -1,
        Some("default") => 0,
        Some("immersiveSticky") => 1,
        Some(other) => return Err(format!("unknown system bars behavior {other}")),
    };
    let icons = match request.icons.as_deref() {
        None => -1,
        Some("auto") => 0,
        Some("light") => 1,
        Some("dark") => 2,
        Some(other) => return Err(format!("unknown system bar icons {other}")),
    };
    Ok([
        shown(request.status_bar),
        shown(request.navigation_bar),
        behavior,
        icons,
    ])
}

/// The picker's MIME type filter: the app's own (an image or video type), else the media's.
pub(crate) fn media_type(request: &PickMedia) -> Result<Option<String>, String> {
    let media = match request.media.as_str() {
        "image" => Some("image/*"),
        "video" => Some("video/*"),
        "imageAndVideo" => None,
        other => return Err(format!("unknown media {other}")),
    };
    match &request.mime_type {
        Some(mime) if mime.starts_with("image/") || mime.starts_with("video/") => {
            Ok(Some(mime.clone()))
        }
        Some(mime) => Err(format!(
            "the photo picker shows images and videos, not {mime}"
        )),
        None => Ok(media.map(Into::into)),
    }
}

/// Relative luminance above the middle grey: dark icons read on it.
#[cfg(any(target_os = "android", test))]
fn is_light([r, g, b, a]: [u8; 4]) -> bool {
    let channel = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
    a > 0 && luminance > 0.4
}

/// Whether the system bars are light (dark icons) over a window background (`rgba`) with the
/// app's icons (0 following the background, 1 light, 2 dark). The bars show no colour of their
/// own on any API: the activity's surface spans the window and the app's background is behind
/// them.
#[cfg(any(target_os = "android", test))]
pub(crate) fn system_bar_look(background: [u8; 4], icons: u8) -> bool {
    match icons {
        1 => false,
        2 => true,
        _ => is_light(background),
    }
}

/// What covers the window from all of them (left, top, right, bottom): each side's largest.
#[cfg(any(target_os = "android", test))]
pub(crate) fn covered(parts: [[i32; 4]; 3]) -> [i32; 4] {
    std::array::from_fn(|side| parts.iter().map(|part| part[side]).max().unwrap_or(0))
}

/// The `safeArea` event for the system bars, display cutout and keyboard insets (each left,
/// top, right, bottom in physical pixels), in logical pixels.
#[cfg(any(target_os = "android", test))]
pub(crate) fn safe_area_event(parts: [[i32; 4]; 3], scale: f64) -> Event {
    let edges = |[left, top, right, bottom]: [i32; 4]| {
        let logical = |value: i32| (f64::from(value) / scale * 100.0).round() / 100.0;
        Insets {
            bottom: logical(bottom),
            left: logical(left),
            right: logical(right),
            top: logical(top),
        }
    };
    Event::SafeArea(SafeArea {
        display_cutout: edges(parts[1]),
        keyboard: edges(parts[2]),
        safe_area: edges(covered(parts)),
        system_bars: edges(parts[0]),
    })
}

/// A request's answer: the kind's event of what `outcome` says.
type Kind = fn(RequestAnswer) -> Event;

fn request_answer(id: &str, outcome: Result<(), String>, supported: bool) -> RequestAnswer {
    RequestAnswer {
        error: outcome.err(),
        request_id: id.to_string(),
        supported,
    }
}

fn answer(kind: Kind, id: &str, outcome: Result<(), String>, supported: bool) -> Event {
    kind(request_answer(id, outcome, supported))
}

fn unsupported(kind: Kind, id: &str, what: &str) -> Event {
    answer(
        kind,
        id,
        Err(format!("{what} is available on Android only")),
        false,
    )
}

/// The service has none of these: a desktop, unless `TARVE_DEVICE=fake` answers.
fn desktop() -> bool {
    cfg!(not(target_os = "android")) && !fake::enabled()
}

/// A request the checks refused: a desktop says it has no such service instead.
fn refuse(kind: Kind, id: &str, what: &str, message: String) -> Event {
    if desktop() {
        return unsupported(kind, id, what);
    }
    answer(kind, id, Err(message), true)
}

/// Plays a vibration pattern (or stops one).
pub(crate) fn vibrate(request: &Vibrate) -> Event {
    let id = &request.request_id;
    let timings = match vibration_timings(&request.pattern) {
        Ok(timings) => timings,
        Err(message) => return refuse(Event::Vibrate, id, "vibrate", message),
    };
    if fake::enabled() {
        return answer(Event::Vibrate, id, Ok(()), true);
    }
    #[cfg(target_os = "android")]
    {
        use crate::android::system_ui::Vibration;
        match crate::android::system_ui::vibrate(&timings) {
            Ok(Vibration::Played) => answer(Event::Vibrate, id, Ok(()), true),
            Ok(Vibration::NoVibrator) => answer(Event::Vibrate,
                id,
                Err("this device has no vibrator".into()),
                false,
            ),
            Ok(Vibration::NotDeclared) => answer(Event::Vibrate,
                id,
                Err("the APK does not declare the VIBRATE permission: add it to package.json tarve.android.permissions".into()),
                false,
            ),
            Err(message) => answer(Event::Vibrate, id, Err(message), true),
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = timings;
        unsupported(Event::Vibrate, id, "vibrate")
    }
}

/// A system haptic; `performed` is false when the user's settings turned it off.
pub(crate) fn haptic_feedback(request: &HapticFeedback) -> Event {
    let (supported, outcome) = match haptic_constant(&request.feedback) {
        None if desktop() => (
            false,
            Err("hapticFeedback is available on Android only".to_string()),
        ),
        None => (
            true,
            Err(format!("unknown haptic feedback {}", request.feedback)),
        ),
        Some(_) if fake::enabled() => (true, Ok(true)),
        #[cfg(target_os = "android")]
        Some(constant) => (true, crate::android::system_ui::haptic_feedback(constant)),
        #[cfg(not(target_os = "android"))]
        Some(_) => (
            false,
            Err("hapticFeedback is available on Android only".to_string()),
        ),
    };
    let performed = outcome.as_ref().is_ok_and(|performed| *performed);
    let answer = request_answer(&request.request_id, outcome.map(|_| ()), supported);
    Event::HapticFeedback(HapticAnswer {
        error: answer.error,
        performed,
        request_id: answer.request_id,
        supported: answer.supported,
    })
}

/// Locks the screen to an orientation, or lets it follow the device again.
pub(crate) fn orientation(request: &Orientation) -> Event {
    let id = &request.request_id;
    let constant = match orientation_constant(request.lock.as_deref()) {
        Ok(constant) => constant,
        Err(message) => return refuse(Event::Orientation, id, "lockOrientation", message),
    };
    if fake::enabled() {
        return answer(Event::Orientation, id, Ok(()), true);
    }
    #[cfg(target_os = "android")]
    {
        answer(
            Event::Orientation,
            id,
            crate::android::system_ui::orientation(constant),
            true,
        )
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = constant;
        unsupported(Event::Orientation, id, "lockOrientation")
    }
}

/// Shows or hides the bars, picks their behavior and icon colour, and lays the UI out under
/// them or not.
pub(crate) fn system_bars(request: &SystemBars) -> Event {
    let id = &request.request_id;
    let bars = match system_bars_request(request) {
        Ok(bars) => bars,
        Err(message) => return refuse(Event::SystemBars, id, "setSystemBars", message),
    };
    if fake::enabled() {
        return answer(Event::SystemBars, id, Ok(()), true);
    }
    #[cfg(target_os = "android")]
    {
        answer(
            Event::SystemBars,
            id,
            crate::android::system_ui::system_bars(bars, request.edge_to_edge),
            true,
        )
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = bars;
        unsupported(Event::SystemBars, id, "setSystemBars")
    }
}

/// A `pickMedia` answer: the URIs picked (none when canceled).
pub(crate) fn pick_media_event(
    id: &str,
    uris: &[String],
    error: Option<&str>,
    supported: bool,
) -> Event {
    Event::PickMedia(PickMediaAnswer {
        error: error.map(str::to_string),
        request_id: id.to_string(),
        supported,
        uris: uris.to_vec(),
    })
}

/// Opens the photo picker; the answer goes to `events` once the user picked or canceled.
pub(crate) fn pick_media(request: PickMedia, events: EventSink) {
    let id = &request.request_id;
    let refuse = |message: &str| {
        if desktop() {
            pick_media_event(
                id,
                &[],
                Some("pickMedia is available on Android only"),
                false,
            )
        } else {
            pick_media_event(id, &[], Some(message), true)
        }
    };
    let mime = match media_type(&request) {
        Ok(mime) => mime,
        Err(message) => return events.push(refuse(&message)),
    };
    if request.max == Some(0) {
        return events.push(refuse("max must be at least 1"));
    }
    if fake::enabled() {
        return events.push(fake::pick_media(&request));
    }
    #[cfg(target_os = "android")]
    if let Err(message) = crate::android::media_picker::start(&request, mime.as_deref()) {
        events.push(pick_media_event(id, &[], Some(&message), true));
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = mime;
        events.push(pick_media_event(
            id,
            &[],
            Some("pickMedia is available on Android only"),
            false,
        ));
    }
}

fn read_content_failed(answer: RequestAnswer) -> Event {
    Event::ReadContent(BytesAnswer {
        data: None,
        error: answer.error,
        request_id: answer.request_id,
        supported: answer.supported,
    })
}

/// A `content://` URI's bytes. It reads the whole document: the caller runs it off the event
/// loop.
pub(crate) fn read_content(request: &ReadContent) -> Event {
    let id = &request.request_id;
    if !request.uri.starts_with("content://") {
        return refuse(
            read_content_failed,
            id,
            "readContent",
            format!("{} is not a content:// URI", request.uri),
        );
    }
    let read: Result<std::sync::Arc<[u8]>, String> = if fake::enabled() {
        fake::read_content(&request.uri).map(std::sync::Arc::from)
    } else {
        #[cfg(target_os = "android")]
        {
            crate::android::content::read_shared(&request.uri).map_err(|error| error.to_string())
        }
        #[cfg(not(target_os = "android"))]
        {
            return unsupported(read_content_failed, id, "readContent");
        }
    };
    let (data, error) = match read {
        Ok(bytes) => (Some(bytes.into()), None),
        Err(message) => (None, Some(message)),
    };
    Event::ReadContent(BytesAnswer {
        data,
        error,
        request_id: id.to_string(),
        supported: true,
    })
}

#[cfg(test)]
mod tests;
