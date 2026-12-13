use super::{frame_wanted, input_hold_after, scene_frame_deadline};
use std::time::{Duration, Instant};

#[test]
fn scene_frames_that_wake_late_keep_the_display_rate() {
    let epoch = Instant::now();
    let frame_ms = 1000.0 / 60.0;
    // Each frame starts 3 ms after the deadline the last one set: 60 frames still take a second.
    let mut started = epoch + Duration::from_millis(3);
    for _ in 0..60 {
        started = scene_frame_deadline(epoch, started, frame_ms) + Duration::from_millis(3);
    }
    let elapsed = started.duration_since(epoch).as_secs_f64();
    assert!((elapsed - 1.003).abs() < 0.001, "60 frames in {elapsed} s");
}

#[test]
fn a_held_input_during_a_running_hold_keeps_its_deadline() {
    let now = Instant::now();
    let running = Some(now + Duration::from_millis(5));
    assert_eq!(input_hold_after(running, now, false), running);
    assert_eq!(input_hold_after(running, now, true), running);
}

#[test]
fn a_new_hold_waits_10_ms_or_33_once_the_host_answers_held_inputs() {
    let now = Instant::now();
    assert_eq!(
        input_hold_after(None, now, false),
        Some(now + Duration::from_millis(10))
    );
    // A hold that ran out starts again.
    assert_eq!(
        input_hold_after(Some(now), now, true),
        Some(now + Duration::from_millis(33))
    );
}

#[test]
fn a_frame_deferred_by_a_hold_is_asked_for_once_the_hold_ends() {
    let now = Instant::now();
    let held = Some(now + Duration::from_millis(5));
    assert!(!frame_wanted(held, now, true, true));
    // Nothing changed since: the frame the OS asked for during the hold still comes.
    assert!(frame_wanted(None, now, true, false));
    assert!(frame_wanted(Some(now), now, false, true));
    assert!(!frame_wanted(None, now, false, false));
}
