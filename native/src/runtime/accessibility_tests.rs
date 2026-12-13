use super::accessibility_actions::accessibility_scroll_alignment;
use super::accessibility_sync::{accessibility_due, deferred_accessibility};
use crate::tree::AccessibilityScrollAlignment;
use accesskit::{ActionData, ScrollHint};
use std::time::{Duration, Instant};

#[test]
fn an_update_without_a_client_neither_waits_nor_sets_a_timer() {
    let last_sync = Instant::now();
    let interval = Duration::from_millis(100);
    let pending = deferred_accessibility(false, false);
    assert!(!pending);
    assert_eq!(accessibility_due(pending, false, last_sync, interval), None);
    // With a client it waits an interval after the last update.
    let pending = deferred_accessibility(false, true);
    assert!(pending);
    assert_eq!(
        accessibility_due(pending, true, last_sync, interval),
        Some(last_sync + interval)
    );
    // One left waiting for a client that has gone sets no timer.
    assert!(deferred_accessibility(pending, false));
    assert_eq!(accessibility_due(pending, false, last_sync, interval), None);
}

#[test]
fn preserves_vertical_accesskit_scroll_hints_for_text_ranges() {
    assert_eq!(
        accessibility_scroll_alignment(Some(&ActionData::ScrollHint(ScrollHint::TopEdge))),
        Some(AccessibilityScrollAlignment::Top)
    );
    assert_eq!(
        accessibility_scroll_alignment(Some(&ActionData::ScrollHint(ScrollHint::BottomEdge))),
        Some(AccessibilityScrollAlignment::Bottom)
    );
    assert_eq!(
        accessibility_scroll_alignment(Some(&ActionData::ScrollHint(ScrollHint::LeftEdge))),
        None
    );
}
