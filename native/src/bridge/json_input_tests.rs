use super::{MAX_JSON_INPUT_BYTES, read_json};

#[test]
fn input_limit_can_transport_one_maximum_dynamic_image() {
    const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
    let base64_bytes = MAX_IMAGE_BYTES.div_ceil(3) * 4;
    assert!(
        u64::from(MAX_JSON_INPUT_BYTES) > base64_bytes + 1024,
        "JSON input cap must fit a maximum image after base64 expansion"
    );
}

#[test]
fn read_json_rejects_oversized_input_before_dereferencing_the_buffer() {
    let byte = b'0';
    let result = unsafe {
        read_json::<serde_json::Value>(std::ptr::from_ref(&byte), MAX_JSON_INPUT_BYTES + 1)
    };
    assert_eq!(result.unwrap_err(), "Invalid input buffer");
}

#[test]
fn updates_parse_the_same_on_the_fast_path_as_through_the_tagged_enum() {
    use crate::protocol::Command;
    let node = r##"{"id":"a","kind":"view","style":{"width":4,"background":"#fff"},"children":[],"text":"x"}"##;
    for json in [
        format!(r#"{{"type":"patch","nodes":[{node}]}}"#),
        format!(
            r#"{{"type":"mutate","mutations":[{{"type":"patch","node":{node}}},{{"type":"remove","id":"b"}}]}}"#
        ),
        format!(r#"{{"type":"update","root":{node}}}"#),
    ] {
        let fast = Command::from_json(json.as_bytes()).unwrap();
        let tagged: Command = serde_json::from_str(&json).unwrap();
        assert_eq!(format!("{fast:?}"), format!("{tagged:?}"));
    }
    // A malformed update is still an error, and other commands take the tagged enum.
    assert!(Command::from_json(br#"{"type":"patch","nodes":7}"#).is_err());
    assert!(matches!(
        Command::from_json(br#"{"type":"close"}"#).unwrap(),
        Command::Close
    ));
}

// The binary setNodes format is covered by protocol::wire::tests.

#[test]
fn window_commands_and_options_parse() {
    use crate::protocol::{AppBarEdge, Command, WindowChrome, WindowOptions};
    let bounds = Command::from_json(br#"{"type":"windowBounds","x":-10,"width":300}"#).unwrap();
    assert!(matches!(
        bounds,
        Command::WindowBounds { x: Some(x), y: None, width: Some(w), height: None, physical: false }
            if x == -10.0 && w == 300.0
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"windowOpacity","opacity":0.5}"#).unwrap(),
        Command::WindowOpacity { opacity } if opacity == 0.5
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"appBar","edge":"bottom","size":56,"overlap":12}"#).unwrap(),
        Command::AppBar { edge: Some(AppBarEdge::Bottom), size: Some(size), overlap: Some(overlap) }
            if size == 56.0 && overlap == 12.0
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"appBar","edge":null}"#).unwrap(),
        Command::AppBar {
            edge: None,
            size: None,
            overlap: None
        }
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"appBarEvents","enabled":true}"#).unwrap(),
        Command::AppBarEvents { enabled: true }
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"taskbarState","requestId":"r","autoHide":true}"#).unwrap(),
        Command::TaskbarState { request_id, auto_hide: Some(true), always_on_top: None } if request_id == "r"
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"taskbarState","requestId":"r"}"#).unwrap(),
        Command::TaskbarState {
            auto_hide: None,
            always_on_top: None,
            ..
        }
    ));
    assert!(matches!(
        Command::from_json(br##"{"type":"windowBackdrop","backdrop":"acrylic","tint":"#20202080","keepInactive":true}"##).unwrap(),
        Command::WindowBackdrop { backdrop: crate::protocol::WindowBackdrop::Acrylic, tint: Some(tint), keep_inactive: true }
            if tint == "#20202080"
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"windowBackdrop","backdrop":"transparent"}"#).unwrap(),
        Command::WindowBackdrop {
            backdrop: crate::protocol::WindowBackdrop::Transparent,
            tint: None,
            keep_inactive: false
        }
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"screens","requestId":"r"}"#).unwrap(),
        Command::Screens { request_id } if request_id == "r"
    ));
    let base =
        r##""title":"t","width":1,"height":1,"minWidth":1,"minHeight":1,"background":"#000""##;
    let plain: WindowOptions = serde_json::from_str(&format!("{{{base}}}")).unwrap();
    assert_eq!(
        (plain.chrome, plain.opacity, plain.visible),
        (WindowChrome::System, None, true)
    );
    let custom: WindowOptions = serde_json::from_str(&format!(
        r#"{{{base},"chrome":"none","opacity":0.25,"visible":false}}"#
    ))
    .unwrap();
    assert_eq!(
        (custom.chrome, custom.opacity, custom.visible),
        (WindowChrome::None, Some(0.25), false)
    );
    let bar: WindowOptions = serde_json::from_str(&format!(
        r##"{{{base},"chrome":"roundSmall","backdrop":"acrylic","backdropTint":"#20202080","backdropKeepInactive":true}}"##
    ))
    .unwrap();
    assert_eq!(
        (
            bar.chrome,
            bar.backdrop_tint.as_deref(),
            bar.backdrop_keep_inactive
        ),
        (WindowChrome::RoundSmall, Some("#20202080"), true)
    );
    assert!(!plain.backdrop_keep_inactive && plain.backdrop_tint.is_none());
}

#[test]
fn os_window_commands_and_options_parse_and_are_checked() {
    use crate::protocol::{Command, PopupAnchor, PopupAnchorName, WindowOptions, WindowPopup};
    assert!(matches!(
        Command::from_json(br#"{"type":"windowLimits","maxWidth":900,"aspectRatio":1.5}"#).unwrap(),
        Command::WindowLimits { max_width: Some(width), max_height: None, aspect_ratio: Some(ratio) }
            if width == 900.0 && ratio == 1.5
    ));
    assert!(matches!(
        Command::from_json(
            br#"{"type":"windowFeatures","clickThrough":true,"allWorkspaces":true}"#
        )
        .unwrap(),
        Command::WindowFeatures {
            click_through: true,
            content_protection: false,
            all_workspaces: true,
            zoom_shortcuts: false
        }
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"windowZoom","zoom":1.25}"#).unwrap(),
        Command::WindowZoom { zoom } if zoom == 1.25
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"windowIcon","icon":null}"#).unwrap(),
        Command::WindowIcon { icon: None }
    ));
    assert!(matches!(
        Command::from_json(br#"{"type":"windowEvents","enabled":true}"#).unwrap(),
        Command::WindowEvents { enabled: true }
    ));
    // What reaches the window is checked first: no maximum below zero, no zoom past 5.
    let checked = |json: &[u8]| super::validate_command(&Command::from_json(json).unwrap(), false);
    assert!(checked(br#"{"type":"windowLimits","maxHeight":-1}"#).is_err());
    assert!(checked(br#"{"type":"windowLimits","aspectRatio":1000}"#).is_err());
    assert!(checked(br#"{"type":"windowLimits"}"#).is_ok());
    assert!(checked(br#"{"type":"windowZoom","zoom":9}"#).is_err());
    assert!(
        checked(br#"{"type":"toWindow","window":"w","command":{"type":"windowZoom","zoom":0.1}}"#)
            .is_err()
    );

    let base = r##""title":"t","width":400,"height":300,"minWidth":200,"minHeight":100,"background":"#000""##;
    let plain: WindowOptions = serde_json::from_str(&format!("{{{base}}}")).unwrap();
    assert_eq!(
        (
            plain.max_width,
            plain.aspect_ratio,
            plain.zoom,
            plain.owner.as_deref(),
            plain.modal,
            plain.popup.as_ref()
        ),
        (None, None, None, None, false, None)
    );
    assert!(
        !(plain.click_through
            || plain.content_protection
            || plain.all_workspaces
            || plain.zoom_shortcuts)
    );
    let dialog: WindowOptions = serde_json::from_str(&format!(
        r#"{{{base},"maxWidth":800,"maxHeight":600,"aspectRatio":1.333,"clickThrough":true,"contentProtection":true,"allWorkspaces":true,"zoom":1.5,"zoomShortcuts":true,"owner":"main","modal":true}}"#
    ))
    .unwrap();
    assert_eq!(
        (
            dialog.max_width,
            dialog.max_height,
            dialog.aspect_ratio,
            dialog.zoom,
            dialog.owner.as_deref(),
            dialog.modal
        ),
        (
            Some(800.0),
            Some(600.0),
            Some(1.333),
            Some(1.5),
            Some("main"),
            true
        )
    );
    assert!(
        dialog.click_through
            && dialog.content_protection
            && dialog.all_workspaces
            && dialog.zoom_shortcuts
    );
    let tray: WindowOptions =
        serde_json::from_str(&format!(r#"{{{base},"popup":{{"anchor":"tray"}}}}"#)).unwrap();
    assert_eq!(
        tray.popup,
        Some(WindowPopup {
            anchor: PopupAnchor::Named(PopupAnchorName::Tray)
        })
    );
    let point: WindowOptions = serde_json::from_str(&format!(
        r#"{{{base},"popup":{{"anchor":{{"x":10,"y":20,"physical":true}}}}}}"#
    ))
    .unwrap();
    assert_eq!(
        point.popup,
        Some(WindowPopup {
            anchor: PopupAnchor::Rect {
                x: 10.0,
                y: 20.0,
                width: 0.0,
                height: 0.0,
                physical: true
            }
        })
    );

    let document = |window: &str| -> crate::protocol::Document {
        serde_json::from_str(&format!(
            r#"{{"version":{},"window":{{{base}{window}}},"root":{{"id":"root","kind":"window","style":{{}},"children":[]}}}}"#,
            crate::protocol::VERSION
        ))
        .unwrap()
    };
    assert!(super::validate_document(&document("")).is_ok());
    assert!(
        super::validate_document(&document(r#","maxWidth":100"#)).is_err(),
        "the maximum is below the minimum"
    );
    assert!(super::validate_document(&document(r#","zoom":0"#)).is_err());
    assert!(
        super::validate_document(&document(r#","modal":true"#)).is_err(),
        "a modal window needs an owner"
    );
    assert!(
        super::validate_document(&document(r#","popup":{"anchor":{"x":1e300,"y":0}}"#)).is_err()
    );
    assert!(super::validate_document(&document(r#","owner":"main","modal":true"#)).is_ok());
}

#[test]
fn backdrop_tint_is_accent_abgr() {
    use crate::runtime::accent_tint;
    assert_eq!(accent_tint("#11223380"), Some(0x8033_2211));
    assert_eq!(accent_tint("#123"), Some(0xff33_2211));
    assert_eq!(accent_tint("red"), None);
}
