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
fn backdrop_tint_is_accent_abgr() {
    use crate::runtime::accent_tint;
    assert_eq!(accent_tint("#11223380"), Some(0x8033_2211));
    assert_eq!(accent_tint("#123"), Some(0xff33_2211));
    assert_eq!(accent_tint("red"), None);
}
