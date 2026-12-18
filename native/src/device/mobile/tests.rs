use super::*;
use crate::protocol::Command;

#[test]
fn haptics_and_orientations_name_androids_constants() {
    assert_eq!(haptic_constant("longPress"), Some(0));
    assert_eq!(haptic_constant("confirm"), Some(16));
    assert_eq!(haptic_constant("segmentFrequentTick"), Some(27));
    assert_eq!(haptic_constant("buzz"), None);
    assert_eq!(orientation_constant(None), Ok(UNLOCKED));
    assert_eq!(orientation_constant(Some("portrait")), Ok(7));
    assert_eq!(orientation_constant(Some("landscape-secondary")), Ok(8));
    assert_eq!(orientation_constant(Some("any")), Ok(10));
    assert!(orientation_constant(Some("upside-down")).is_err());
}

#[test]
fn a_vibration_pattern_becomes_a_waveform_that_starts_with_a_pause() {
    assert_eq!(vibration_timings(&[200.0]), Ok(vec![0, 200]));
    assert_eq!(
        vibration_timings(&[200.0, 100.5, 300.0]),
        Ok(vec![0, 200, 101, 300])
    );
    // Under a millisecond still vibrates: Android refuses a waveform of zeros.
    assert_eq!(vibration_timings(&[0.5]), Ok(vec![0, 1]));
    // Nothing (or only zeros) stops vibrating.
    assert_eq!(vibration_timings(&[]), Ok(vec![]));
    assert_eq!(vibration_timings(&[0.0, 0.0]), Ok(vec![]));
    assert!(vibration_timings(&[-1.0]).is_err());
    assert!(vibration_timings(&[f64::NAN]).is_err());
}

#[test]
fn system_bars_and_media_requests_are_read_or_refused() {
    let bars = |json: Value| -> SystemBars { serde_json::from_value(json).unwrap() };
    assert_eq!(
        system_bars_request(&bars(json!({"requestId":"r"}))),
        Ok([-1, -1, -1, -1])
    );
    assert_eq!(
        system_bars_request(&bars(
            json!({"requestId":"r", "statusBar":false, "navigationBar":true, "behavior":"immersiveSticky", "icons":"dark"})
        )),
        Ok([0, 1, 1, 2])
    );
    assert!(system_bars_request(&bars(json!({"requestId":"r", "behavior":"lean"}))).is_err());
    assert!(system_bars_request(&bars(json!({"requestId":"r", "icons":"blue"}))).is_err());
    let media = |json: Value| -> PickMedia { serde_json::from_value(json).unwrap() };
    assert_eq!(media_type(&media(json!({"requestId":"r"}))), Ok(None));
    assert_eq!(
        media_type(&media(json!({"requestId":"r", "media":"video"}))),
        Ok(Some("video/*".into()))
    );
    assert_eq!(
        media_type(&media(
            json!({"requestId":"r", "media":"image", "mimeType":"image/gif"})
        )),
        Ok(Some("image/gif".into()))
    );
    assert!(
        media_type(&media(
            json!({"requestId":"r", "mimeType":"application/pdf"})
        ))
        .is_err()
    );
    assert!(media_type(&media(json!({"requestId":"r", "media":"audio"}))).is_err());
}

#[test]
fn the_safe_area_is_each_sides_largest_inset_in_logical_pixels() {
    // Status bar 63 px, gesture bar 42 px, a top cutout, then the keyboard up: at 2.625x.
    let bars = [0, 63, 0, 42];
    let cutout = [0, 80, 0, 0];
    let keyboard = [0, 0, 0, 840];
    assert_eq!(covered([bars, cutout, keyboard]), [0, 80, 0, 840]);
    assert_eq!(
        safe_area_event([bars, cutout, [0; 4]], 2.625),
        json!({
            "type": "safeArea",
            "safeArea": {"top": 30.48, "right": 0.0, "bottom": 16.0, "left": 0.0},
            "systemBars": {"top": 24.0, "right": 0.0, "bottom": 16.0, "left": 0.0},
            "displayCutout": {"top": 30.48, "right": 0.0, "bottom": 0.0, "left": 0.0},
            "keyboard": {"top": 0.0, "right": 0.0, "bottom": 0.0, "left": 0.0},
        })
    );
    assert_eq!(
        safe_area_event([bars, cutout, keyboard], 2.625)["safeArea"]["bottom"],
        json!(320.0)
    );
}

#[test]
fn the_bar_icons_follow_the_background_unless_the_app_chose_them() {
    let white = [255, 255, 255, 255];
    let navy = [15, 23, 42, 255];
    // Following the background: dark icons over a light one, light icons over a dark one.
    assert!(system_bar_look(white, 0));
    assert!(!system_bar_look(navy, 0));
    // The app's choice wins.
    assert!(system_bar_look(navy, 2));
    assert!(!system_bar_look(white, 1));
    // A see-through background is not light.
    assert!(!system_bar_look([255, 255, 255, 0], 0));
}

#[test]
fn the_commands_parse() {
    let command = |json: Value| -> Command { serde_json::from_value(json).unwrap() };
    assert!(matches!(
        command(json!({"type":"vibrate", "requestId":"r", "pattern":[10, 20]})),
        Command::Vibrate(Vibrate { ref pattern, .. }) if pattern == &[10.0, 20.0]
    ));
    assert!(matches!(
        command(json!({"type":"hapticFeedback", "requestId":"r", "feedback":"confirm"})),
        Command::HapticFeedback(HapticFeedback { ref feedback, .. }) if feedback == "confirm"
    ));
    assert!(matches!(
        command(json!({"type":"orientation", "requestId":"r"})),
        Command::Orientation(Orientation { lock: None, .. })
    ));
    assert!(matches!(
        command(json!({"type":"systemBars", "requestId":"r", "edgeToEdge":true})),
        Command::SystemBars(SystemBars {
            edge_to_edge: Some(true),
            ..
        })
    ));
    assert!(matches!(
        command(json!({"type":"pickMedia", "requestId":"r", "multiple":true, "max":3})),
        Command::PickMedia(PickMedia { multiple: true, max: Some(3), ref media, .. }) if media == "imageAndVideo"
    ));
    assert!(matches!(
        command(json!({"type":"readContent", "requestId":"r", "uri":"content://a/b"})),
        Command::ReadContent(ReadContent { ref uri, .. }) if uri == "content://a/b"
    ));
}

/// A desktop has none of these: each request says so, a bad one too.
#[cfg(not(target_os = "android"))]
#[test]
fn desktops_answer_unsupported_even_to_bad_requests() {
    let id = || "r".to_string();
    let no_vibrator = json!({"type":"vibrate", "requestId":"r", "supported":false, "error":"vibrate is available on Android only"});
    for pattern in [vec![100.0], vec![-5.0], vec![5e9]] {
        assert_eq!(
            vibrate(&Vibrate {
                request_id: id(),
                pattern
            }),
            no_vibrator
        );
    }
    assert_eq!(
        haptic_feedback(&HapticFeedback {
            request_id: id(),
            feedback: "confirm".into()
        }),
        json!({"type":"hapticFeedback", "requestId":"r", "supported":false, "performed":false, "error":"hapticFeedback is available on Android only"})
    );
    assert_eq!(
        haptic_feedback(&HapticFeedback {
            request_id: id(),
            feedback: "buzz".into()
        }),
        json!({"type":"hapticFeedback", "requestId":"r", "supported":false, "performed":false, "error":"hapticFeedback is available on Android only"})
    );
    for lock in ["portrait", "upside-down"] {
        assert_eq!(
            orientation(&Orientation {
                request_id: id(),
                lock: Some(lock.into())
            })["supported"],
            json!(false)
        );
    }
    for behavior in [None, Some("lean".to_string())] {
        assert_eq!(
            system_bars(&SystemBars {
                request_id: id(),
                status_bar: Some(false),
                behavior,
                ..Default::default()
            })["supported"],
            json!(false)
        );
    }
    assert_eq!(
        read_content(
            &ReadContent {
                request_id: id(),
                uri: "content://media/1".into()
            },
            false
        ),
        json!({"type":"readContent", "requestId":"r", "supported":false, "error":"readContent is available on Android only"})
    );
    assert_eq!(
        read_content(
            &ReadContent {
                request_id: id(),
                uri: "/etc/passwd".into()
            },
            false
        ),
        json!({"type":"readContent", "requestId":"r", "supported":false, "error":"readContent is available on Android only"})
    );
}
