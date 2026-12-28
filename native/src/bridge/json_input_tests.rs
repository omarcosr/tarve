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

/// The command reader before `decode`: serde's internally tagged derive (with the update structs
/// it read a frame's text by), for the commands these tests send. Same variant and field names
/// as `Command`'s, so the two print alike.
mod before {
    #![expect(
        dead_code,
        reason = "the fields are read through `Debug`, which the lint passes over"
    )]
    use crate::protocol::Node;
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    #[serde(tag = "type", rename_all = "camelCase")]
    enum Command {
        ToWindow {
            window: String,
            command: Box<Command>,
        },
        Patch {
            nodes: Vec<Node>,
        },
        Mutate {
            mutations: Vec<TreeMutation>,
        },
        Update {
            root: Box<Node>,
        },
        Close,
        WindowTitle {
            title: String,
        },
        WindowBounds {
            x: Option<f64>,
            y: Option<f64>,
            width: Option<f64>,
            height: Option<f64>,
            #[serde(default)]
            physical: bool,
        },
        Focus {
            id: String,
            #[serde(default, rename = "preventScroll")]
            prevent_scroll: bool,
        },
        Announce {
            text: String,
            #[serde(default)]
            politeness: Option<String>,
        },
    }

    #[derive(Debug, Deserialize)]
    #[serde(tag = "type", rename_all = "camelCase")]
    enum TreeMutation {
        Create { node: Box<Node> },
        Patch { node: Box<Node> },
        Children { id: String, children: Vec<String> },
        Remove { id: String },
    }

    pub(super) fn read(bytes: &[u8]) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Patch {
            nodes: Vec<Node>,
        }
        #[derive(Deserialize)]
        struct Mutate {
            mutations: Vec<TreeMutation>,
        }
        #[derive(Deserialize)]
        struct Update {
            root: Box<Node>,
        }
        let command = if bytes.starts_with(br#"{"type":"patch","#) {
            serde_json::from_slice::<Patch>(bytes)
                .map(|patch| Command::Patch { nodes: patch.nodes })
        } else if bytes.starts_with(br#"{"type":"mutate","#) {
            serde_json::from_slice::<Mutate>(bytes).map(|mutate| Command::Mutate {
                mutations: mutate.mutations,
            })
        } else if bytes.starts_with(br#"{"type":"update","#) {
            serde_json::from_slice::<Update>(bytes)
                .map(|update| Command::Update { root: update.root })
        } else {
            serde_json::from_slice(bytes)
        };
        command
            .map(|command| format!("{command:?}"))
            .map_err(|error| error.to_string())
    }
}

fn read_now(bytes: &[u8]) -> Result<String, String> {
    crate::protocol::Command::from_json(bytes)
        .map(|command| format!("{command:?}"))
        .map_err(|error| error.to_string())
}

/// A command as a host writes it (an object, its `type` first or among the other keys) reads to
/// what the reader before `decode` read it to, and what that reader refused is refused: unknown
/// variants, a repeated `type` or field, missing fields, values of another type, broken text.
#[test]
fn commands_read_and_are_refused_as_the_tagged_derive_did() {
    let node = r##"{"id":"a","kind":"view","style":{"width":4,"background":"#fff"},"children":[],"text":"x"}"##;
    let read = [
        r#"{"type":"close"}"#.to_owned(),
        r#"{"type":"close","extra":[1,{"a":null}]}"#.into(),
        r#" {"type":"focus","id":"a"} "#.into(),
        r#"{"id":"a","type":"focus","preventScroll":true}"#.into(),
        r#"{"t\u0079pe":"focus","id":"a"}"#.into(),
        r#"{"type":"windowTitle","title":"a \"b\""}"#.into(),
        r#"{"type":"windowBounds","x":-10,"width":300}"#.into(),
        r#"{"type":"announce","text":"x"}"#.into(),
        r#"{"type":"toWindow","window":"w","command":{"type":"focus","id":"a"}}"#.into(),
        r#"{"command":{"id":"a","type":"focus"},"type":"toWindow","window":"w"}"#.into(),
        format!(r#"{{"type":"patch","nodes":[{node}]}}"#),
        format!(r#"{{"type":"patch","type":"close","nodes":[{node}]}}"#),
        format!(r#"{{"nodes":[{node}],"type":"patch"}}"#),
        format!(r#"{{"type":"update","root":{node}}}"#),
        format!(
            r#"{{"type":"mutate","mutations":[{{"type":"create","node":{node}}},{{"type":"remove","id":"b"}}]}}"#
        ),
        r#"{"mutations":[{"id":"b","type":"remove"}],"type":"mutate"}"#.into(),
        format!(
            r#"{{"type":"toWindow","window":"w","command":{{"type":"patch","nodes":[{node}]}}}}"#
        ),
    ];
    for text in &read {
        let now = read_now(text.as_bytes());
        assert!(now.is_ok(), "{text}: {now:?}");
        assert_eq!(now, before::read(text.as_bytes()), "{text}");
    }
    let refused = [
        r#"{"type":"bogus"}"#,
        r#"{"type":5}"#,
        r#"{"id":"a"}"#,
        r#"{"type":"close","type":"focus"}"#,
        r#"{"type":"focus","id":"a","t\u0079pe":"close"}"#,
        r#"{"type":"focus","id":5}"#,
        r#"{"type":"focus"}"#,
        r#"{"type":"focus","id":"a","id":"b"}"#,
        r#"{"type":"focus","id":"a"} x"#,
        r#"{"type":"focus","id":"a""#,
        r#"{"type":"focus","id":5,"x":1e400}"#,
        r#"{"type":"bogus","id":"a" "x"}"#,
        r#"{"type":"windowTitle","title":"\ud800"}"#,
        r#""close""#,
        "5",
        "null",
        "[]",
        "[5]",
        r#"["bogus"]"#,
        r#"["focus"]"#,
        r#"["close",1]"#,
        r#"["focus","a",true,"x"]"#,
        r#"{"type":"patch","nodes":7}"#,
        r#"{"type":"patch"}"#,
        r#"{"nodes":7,"type":"patch"}"#,
        r#"{"type":"mutate","mutations":[{"type":"remove","id":5}]}"#,
        r#"{"type":"mutate","mutations":[{"type":"remove","id":5}] , "x":1}"#,
        r#"{"type":"mutate","mutations":[{"type":"remove","id":"a"}, {"type":"remove","id":5} ,{"type":"remove"}]}"#,
        r#"{"type":"mutate","mutations":[{"type":"bogus"}]}"#,
        r#"{"type":"mutate","mutations":[{"type":5}]}"#,
        r#"{"type":"mutate","mutations":[{"id":"a"}]}"#,
        r#"{"type":"mutate","mutations":[{"type":"remove","type":"create"}]}"#,
        r#"{"type":"mutate","mutations":[{"type":"create"}]}"#,
        r#"{"type":"mutate","mutations":[{"type":"children","id":"a"}]}"#,
        r#"{"type":"mutate","mutations":[{"type":"remove","id":"a","id":"b"}]}"#,
        r#"{"type":"mutate","mutations":[["remove"]]}"#,
        r#"{"type":"mutate","mutations":[["remove","a","b"]]}"#,
        r#"{"type":"mutate","mutations":[{"type":"create","node":{"id":"a"}}]}"#,
        r#"{"type":"mutate","mutations":[{"type":"create","node":{"id":"a","kind":"view","inputType":5}}]}"#,
        r#"{"mutations":[{"type":"remove","id":5}],"type":"mutate"}"#,
        r#"{"type":"toWindow","window":"w","command":{"type":"bogus"}}"#,
        r#"{"type":"toWindow","window":"w","command":{"type":"focus","id":5}}"#,
        r#"{"type":"toWindow","window":5,"command":{"type":"close"}}"#,
        r#"{"type":"toWindow","window":"w","command":{"type":"close","type":"x"}}"#,
        r#"{"type":"toWindow","window":"w","command":{"type":"mutate","mutations":[{"type":"remove","id":5}]}}"#,
        r#"{"type":"toWindow","window":"w","command":["focus"]}"#,
    ];
    for text in refused {
        assert!(before::read(text.as_bytes()).is_err(), "{text}");
        assert!(read_now(text.as_bytes()).is_err(), "{text}");
    }
    // Forms that reader also took and no host writes: a command or a mutation as a sequence, a
    // field a mutation's kind has no use for (read as the kinds that have it).
    for text in [
        r#"["close"]"#,
        r#"["focus","a",true]"#,
        r#"{"type":"mutate","mutations":[["remove","b"],["children","r",["a"]]]}"#,
        r#"{"type":"mutate","mutations":[{"node":{"bad":1},"type":"remove","id":"b"}]}"#,
    ] {
        assert!(before::read(text.as_bytes()).is_ok(), "{text}");
        assert!(read_now(text.as_bytes()).is_err(), "{text}");
    }
    // The commands of every frame pass a repeated `type` over wherever it stands (that reader only
    // at the text's start), as they read no `type`.
    let repeated = r#"{"nodes":[],"type":"patch","type":"close"}"#;
    assert!(before::read(repeated.as_bytes()).is_err());
    assert_eq!(
        read_now(repeated.as_bytes()).unwrap(),
        "Patch { nodes: [] }"
    );
}

/// Refusals name what is wrong.
#[test]
fn refused_commands_say_why() {
    let message = |text: &str| read_now(text.as_bytes()).unwrap_err();
    for repeated in [
        r#"{"type":"close","type":"focus"}"#,
        r#"{"id":"a","type":"focus","type":"close"}"#,
        r#"{"type":"toWindow","window":"w","command":{"type":"close","type":"x"}}"#,
    ] {
        assert!(
            message(repeated).starts_with("duplicate field `type`"),
            "{repeated}"
        );
    }
    assert!(message(r#"{"id":"a"}"#).starts_with("missing field `type`"));
    assert!(message(r#"{"type":"bogus"}"#).starts_with("unknown variant `bogus`, expected one of"));
    let sequence = message("[]");
    assert!(
        sequence.starts_with("invalid length 0, expected a command: an object with a `type`"),
        "{sequence}"
    );
    assert_eq!(
        message(r#"{"type":"focus","id":5}"#),
        "invalid type: integer `5`, expected a string at line 1 column 22"
    );
    assert_eq!(
        message(r#"{"type":"toWindow","window":"w","command":{"type":"focus","id":5}}"#),
        "invalid type: integer `5`, expected a string at line 1 column 66",
        "the window command's position, not one in its own text"
    );
}

fn nested_windows(depth: usize) -> Vec<u8> {
    let mut text = Vec::new();
    for _ in 0..depth {
        text.extend_from_slice(br#"{"type":"toWindow","window":"a","command":"#);
    }
    text.extend_from_slice(br#"{"type":"close"}"#);
    text.extend(std::iter::repeat_n(b'}', depth));
    text
}

/// A window command in another is refused while reading, with the message the check of what
/// reaches a window gives it: the reader does not recurse into it, however deep the text nests
/// them (it overflowed the stack before; the derive before `decode` stopped at serde's limit).
#[test]
fn window_commands_nested_in_window_commands_are_refused_without_recursing() {
    use crate::protocol::Command;
    assert!(matches!(
        Command::from_json(&nested_windows(1)),
        Ok(Command::ToWindow { .. })
    ));
    for depth in [2, 3, 60, 100_000] {
        let text = nested_windows(depth);
        let read = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || read_now(&text))
            .unwrap()
            .join()
            .unwrap();
        let message = read.unwrap_err();
        assert!(
            message.starts_with("A window command cannot open or address another window"),
            "depth {depth}: {message}"
        );
    }
    assert!(before::read(&nested_windows(100_000)).is_err());
}

#[test]
fn a_type_after_other_keys_is_found_past_their_values() {
    use crate::protocol::Command;
    let read = |json: &[u8]| format!("{:?}", Command::from_json(json).unwrap());
    let leading = read(
        br#"{"type":"toWindow","window":"w","command":{"type":"announce","text":"a \"}] b\\","politeness":"polite"}}"#,
    );
    for json in [
        br#"{"command":{"politeness":"polite","text":"a \"}] b\\","type":"announce"},"type":"toWindow","window":"w"}"#
            .as_slice(),
        br#" { "window" : "w" , "command" : { "text" : "a \"}] b\\" ,"politeness":"polite", "type" : "announce" } , "type" : "toWindow" } "#,
        // An escape in a key: read by serde's pass over the keys instead.
        br#"{"window":"w","command":{"text":"a \"}] b\\","politeness":"polite","type":"announce"},"t\u0079pe":"toWindow"}"#,
    ] {
        assert_eq!(read(json), leading);
    }
    assert_eq!(
        read(br#"{"id":"list","smooth":true,"y":-1.25e2,"type":"scrollTo"}"#),
        read(br#"{"type":"scrollTo","id":"list","smooth":true,"y":-1.25e2}"#)
    );
    for broken in [
        br#"{"id":"a"}"#.as_slice(),
        br#"{"id":["a"},"type":"close"}"#,
        br#"{"id":"a\"#,
        br#"{"id":"a","type":"close""#,
        b"[]",
    ] {
        assert!(Command::from_json(broken).is_err());
    }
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
