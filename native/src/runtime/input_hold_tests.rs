use super::{frame_wanted, input_hold_after};
use std::time::{Duration, Instant};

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
