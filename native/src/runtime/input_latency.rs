//! How long the inputs JS answers (a click's release, a key) take to reach the screen, by phase,
//! for `app.stats()` (`input`): native gets the input, JS takes its event, JS's update reaches
//! the window's thread, the update is applied, its frame starts, is presented, and the next
//! vblank (when the compositor latches it, on Windows) comes.
use crate::stats::Samples;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// An input still waiting for its answer, or a stray one: after this its timing is dropped.
const STALE: Duration = Duration::from_secs(1);

struct Pending {
    arrived: Instant,
    received: Option<Instant>,
    applied: Option<Instant>,
    frame_started: Option<Instant>,
    updates: u32,
}

#[derive(Default)]
pub(crate) struct InputLatency {
    pending: Option<Pending>,
    /// Input arrival to JS taking its first event.
    wake: Samples,
    /// JS taking the event to its update reaching the window's thread (handlers, render, send).
    js: Samples,
    /// The answer reaching the window's thread to it applied.
    apply: Samples,
    /// Applied to the frame starting.
    to_frame: Samples,
    /// Frame start to present returning (layout, paint, render, present).
    frame: Samples,
    /// Present returning to the next vblank (Windows: the compositor's latch).
    to_vblank: Samples,
    /// Input arrival to the next vblank after its frame was presented (present elsewhere).
    total: Samples,
    /// Updates applied before the answering frame (more than one: the answer came in parts).
    updates: Samples,
    /// Frames presented after an input and before its answer: the input shown without it.
    early_frames: u32,
    /// Inputs whose answer left nothing to draw.
    unframed: u32,
}

impl InputLatency {
    pub(crate) fn arrived(&mut self, at: Instant) {
        crate::bridge::arm_input_take();
        self.pending = Some(Pending {
            arrived: at,
            received: None,
            applied: None,
            frame_started: None,
            updates: 0,
        });
    }

    /// An app update reached the window's thread at `received` and was applied by now: the
    /// first after the input is its answer. An answer that leaves nothing to draw ends the
    /// input's timing, so a later frame of something else is not taken for it.
    pub(crate) fn updated(&mut self, received: Instant, frame_coming: bool) {
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        if pending.frame_started.is_some() {
            return;
        }
        pending.updates += 1;
        if pending.received.is_some() {
            return;
        }
        pending.received = Some(received);
        pending.applied = Some(Instant::now());
        if !frame_coming {
            self.pending = None;
            self.unframed += 1;
        }
    }

    pub(crate) fn frame_started(&mut self, at: Instant) {
        if let Some(pending) = self.pending.as_mut() {
            if at.duration_since(pending.arrived) > STALE {
                self.pending = None;
            } else if pending.received.is_some() {
                pending.frame_started.get_or_insert(at);
            }
        }
    }

    pub(crate) fn presented(&mut self) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        let (Some(received), Some(applied), Some(frame_started)) =
            (pending.received, pending.applied, pending.frame_started)
        else {
            self.early_frames += 1;
            return;
        };
        let pending = self.pending.take().expect("pending input");
        let now = Instant::now();
        let to_vblank = until_vblank();
        let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
        let taken = crate::bridge::input_taken()
            .filter(|taken| *taken >= pending.arrived && *taken <= received);
        if let Some(taken) = taken {
            self.wake.push(ms(taken - pending.arrived));
            self.js.push(ms(received - taken));
        }
        self.apply.push(ms(applied - received));
        self.to_frame
            .push(ms(frame_started.saturating_duration_since(applied)));
        self.frame.push(ms(now - frame_started));
        self.to_vblank.push(ms(to_vblank));
        self.total.push(ms(now - pending.arrived) + ms(to_vblank));
        self.updates.push(f64::from(pending.updates));
    }

    pub(crate) fn summary(&self) -> Value {
        json!({
            "wake": self.wake.summary(),
            "js": self.js.summary(),
            "apply": self.apply.summary(),
            "toFrame": self.to_frame.summary(),
            "frame": self.frame.summary(),
            "toVblank": self.to_vblank.summary(),
            "total": self.total.summary(),
            "updates": self.updates.summary(),
            "earlyFrames": self.early_frames,
            "unframed": self.unframed,
        })
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

/// From now to the display's next vblank, as the compositor reports its timing.
#[cfg(target_os = "windows")]
fn until_vblank() -> Duration {
    use windows_sys::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
    unsafe extern "system" {
        fn QueryPerformanceCounter(count: *mut i64) -> i32;
        fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
    }
    // SAFETY: DWM_TIMING_INFO is plain integers, valid all zero.
    let mut info: DWM_TIMING_INFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<DWM_TIMING_INFO>() as u32;
    let (mut now, mut frequency) = (0i64, 0i64);
    // SAFETY: the out-parameters are valid and sized; a null window asks for the desktop's timing.
    let ok = unsafe {
        DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut info) == 0
            && QueryPerformanceCounter(&mut now) != 0
            && QueryPerformanceFrequency(&mut frequency) != 0
    };
    let period = info.qpcRefreshPeriod as i64;
    if !ok || period <= 0 || frequency <= 0 {
        return Duration::ZERO;
    }
    let since = (now - info.qpcVBlank as i64).rem_euclid(period);
    Duration::from_secs_f64((period - since) as f64 / frequency as f64)
}

#[cfg(not(target_os = "windows"))]
fn until_vblank() -> Duration {
    Duration::ZERO
}

#[cfg(test)]
mod tests {
    use super::InputLatency;
    use std::time::Instant;

    #[test]
    fn an_answer_with_nothing_to_draw_is_not_timed_to_a_later_frame() {
        let mut latency = InputLatency::default();
        latency.arrived(Instant::now());
        latency.updated(Instant::now(), false);
        // A frame of something else (a hover) comes later.
        latency.updated(Instant::now(), true);
        latency.frame_started(Instant::now());
        latency.presented();
        let summary = latency.summary();
        assert_eq!(summary["total"]["count"], 0);
        assert_eq!(summary["unframed"], 1);
        assert_eq!(summary["earlyFrames"], 0);
    }

    #[test]
    fn an_answer_that_draws_is_timed_to_its_frame() {
        let mut latency = InputLatency::default();
        latency.arrived(Instant::now());
        latency.updated(Instant::now(), true);
        latency.frame_started(Instant::now());
        latency.presented();
        let summary = latency.summary();
        assert_eq!(summary["total"]["count"], 1);
        assert_eq!(summary["unframed"], 0);
    }
}
