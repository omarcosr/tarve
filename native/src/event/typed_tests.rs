//! Every typed event is the JSON its call site's `json!` was, byte for byte: each case pairs the
//! typed value with the `json!` it replaced (fields of an `f32` as `json!` took them, optional
//! fields present and absent), from the main window and from another one with a hold.
use super::*;
use crate::protocol::SelectionDirection;
use serde_json::json;

const HELD_AT: f64 = 1_700_000_000_123.5;

/// `event` from the main window, and from window `w` held at `HELD_AT`, as `legacy` was.
pub(super) fn same(event: Event, legacy: Value) {
    assert_eq!(
        String::from_utf8(event.to_json()).unwrap(),
        legacy.to_string(),
        "{event:?}"
    );
    let mut enveloped = legacy;
    enveloped["window"] = json!("w");
    enveloped["held"] = json!(true);
    enveloped["heldAt"] = json!(HELD_AT);
    let envelope = Envelope {
        window: Some("w"),
        held_at: Some(HELD_AT),
    };
    assert_eq!(
        String::from_utf8(event.json_bytes(envelope, false)).unwrap(),
        enveloped.to_string(),
        "{event:?} in window w, held"
    );
}

fn details() -> PointerDetails {
    PointerDetails {
        x: 12.5,
        y: 3.0,
        window_x: 120.4,
        window_y: 80.0,
        button: 2,
        click_count: 2,
        pointer_type: "pen",
        pressure: 0.5,
        tilt_x: f64::from(12.7_f32),
        tilt_y: -3.0,
        twist: 0.0,
        keys: Keys {
            ctrl: true,
            alt: false,
            shift: true,
            meta: false,
        },
    }
}

/// `dom_pointer_event`'s fields.
fn legacy_pointer(kind: &str, id: &str) -> Value {
    json!({
        "type": kind, "id": id, "x": 12.5, "y": 3.0, "windowX": 120.4, "windowY": 80.0,
        "button": 2_i64, "clickCount": 2_u32, "pointerType": "pen", "pressure": 0.5,
        "tiltX": 12.7_f32, "tiltY": -3.0, "twist": 0.0,
        "ctrlKey": true, "altKey": false, "shiftKey": true, "metaKey": false
    })
}

fn pixels(bytes: &[u8]) -> ImagePixels {
    ImagePixels {
        height: 1,
        rgba: bytes.into(),
        width: 2,
    }
}

#[test]
fn unit_events_are_their_type_alone() {
    same(Event::Closed, json!({"type":"closed"}));
    same(Event::LastWindowClosed, json!({"type":"lastWindowClosed"}));
    same(Event::CloseRequest, json!({"type":"closeRequest"}));
    same(Event::Background, json!({"type":"background"}));
}

#[test]
fn pointer_events_are_the_dom_pointer_events_they_were() {
    let id = "list/k:row-1";
    for (make, kind) in [
        (
            Event::PointerDown as fn(PointerEvent) -> Event,
            "pointerDown",
        ),
        (Event::PointerUp, "pointerUp"),
        (Event::PointerCancel, "pointerCancel"),
        (Event::DoubleClick, "doubleClick"),
    ] {
        same(
            make(PointerEvent {
                id: id.into(),
                details: details(),
            }),
            legacy_pointer(kind, id),
        );
    }
    same(
        Event::Click(Click {
            id: id.into(),
            index: None,
            pointer: Some(details()),
        }),
        legacy_pointer("click", id),
    );
    same(
        Event::Click(Click::of(id)),
        json!({"type":"click", "id":id}),
    );
    let mut wheel = legacy_pointer("wheel", id);
    wheel["deltaX"] = json!(-0.0);
    wheel["deltaY"] = json!(33.333333333333336);
    wheel["seq"] = json!(7_u64);
    same(
        Event::Wheel(WheelEvent {
            id: id.into(),
            details: details(),
            turn: WheelTurn {
                delta_x: -0.0,
                delta_y: 33.333333333333336,
                seq: 7,
            },
        }),
        wheel,
    );
}

#[test]
fn events_naming_a_node_are_its_id() {
    for (make, kind) in [
        (Event::Blur as fn(Target) -> Event, "blur"),
        (Event::Focus, "focus"),
        (Event::PointerLeave, "pointerLeave"),
        (Event::Outside, "outside"),
        (Event::LongPress, "longPress"),
        (Event::DragCancel, "dragCancel"),
        (Event::FileDragLeave, "fileDragLeave"),
        (Event::DataDragLeave, "dataDragLeave"),
        (Event::ThumbnailButton, "thumbnailButton"),
    ] {
        same(
            make(Target::new("größe")),
            json!({"type":kind, "id":"größe"}),
        );
    }
}

#[test]
fn input_events_are_what_the_tree_built() {
    same(
        Event::Key(Key::new("grid", "ArrowDown")),
        json!({"type":"key", "id":"grid", "key":"ArrowDown"}),
    );
    same(
        Event::Hover(Hover {
            entered: false,
            id: "b".into(),
            index: None,
        }),
        json!({"type":"hover", "id":"b", "entered":false}),
    );
    same(
        Event::ValueChange(ValueChange {
            id: "volume".into(),
            value: f64::from(0.3_f32),
        }),
        json!({"type":"valueChange", "id":"volume", "value":0.3_f32}),
    );
    for (make, kind) in [
        (Event::Change as fn(TextValue) -> Event, "change"),
        (Event::Submit, "submit"),
    ] {
        same(
            make(TextValue {
                id: "name".into(),
                value: "Ann \"quoted\"\n".into(),
                edits: None,
            }),
            json!({"type":kind, "id":"name", "value":"Ann \"quoted\"\n"}),
        );
    }
    same(
        Event::Change(TextValue {
            id: "name".into(),
            value: "Ann".into(),
            edits: Some(7),
        }),
        json!({"type":"change", "id":"name", "value":"Ann", "edits":7}),
    );
    same(
        Event::DragStart(DragStart {
            id: "card".into(),
            x: 10.25,
            y: f64::from(4.1_f32),
        }),
        json!({"type":"dragStart", "id":"card", "x":10.25, "y":4.1_f32}),
    );
    for target in [Some("done".to_string()), None] {
        same(
            Event::Drop(DragDrop {
                id: "card".into(),
                target: target.clone(),
                x: 1.0,
                y: 2.5,
            }),
            json!({"type":"drop", "id":"card", "target":target, "x":1.0, "y":2.5}),
        );
    }
    for target in [Some("field".to_string()), None] {
        same(
            Event::Escape(Escape {
                target: target.clone(),
            }),
            json!({"type":"escape", "target":target}),
        );
    }
    same(
        Event::Context(Context {
            id: "editor".into(),
            seq: Some(3),
            x: 5.0,
            y: 6.5,
        }),
        json!({"type":"context", "id":"editor", "seq":3_u64, "x":5.0, "y":6.5}),
    );
    same(
        Event::Context(Context {
            id: "editor".into(),
            seq: None,
            x: 5.0,
            y: 6.5,
        }),
        json!({"type":"context", "id":"editor", "x":5.0, "y":6.5}),
    );
    same(
        Event::MarkdownLink(MarkdownLink {
            href: "https://example.com/?a=1&b=2".into(),
            id: "doc".into(),
        }),
        json!({"type":"markdownLink", "id":"doc", "href":"https://example.com/?a=1&b=2"}),
    );
    same(
        Event::DiffToggleFile(DiffToggleFile {
            id: "diff".into(),
            path: "src/a.rs".into(),
        }),
        json!({"type":"diffToggleFile", "id":"diff", "path":"src/a.rs"}),
    );
    for path in [Some("src/a.rs".to_string()), None] {
        same(
            Event::DiffShowMore(DiffShowMore {
                hidden: 12,
                id: "diff".into(),
                path: path.clone(),
            }),
            json!({"type":"diffShowMore", "id":"diff", "path":path, "hidden":12_usize}),
        );
        same(
            Event::DiffLineClick(DiffLineClick {
                id: "diff".into(),
                new_line: Some(4),
                old_line: None,
                path: path.clone(),
                text: "+ x".into(),
            }),
            json!({"type":"diffLineClick", "id":"diff", "path":path, "oldLine":null,
                "newLine":4_u32, "text":"+ x"}),
        );
    }
    same(
        Event::TextInput(TextEntry {
            id: "client".into(),
            text: "é".into(),
        }),
        json!({"type":"textInput", "id":"client", "text":"é"}),
    );
    same(
        Event::TypeAhead(TypeAhead {
            id: "list".into(),
            query: "ba".into(),
            target: "banana".into(),
        }),
        json!({"type":"typeAhead", "id":"list", "query":"ba", "target":"banana"}),
    );
    for (make, kind) in [
        (Event::FocusEnter as fn(FocusWithin) -> Event, "focusEnter"),
        (Event::FocusLeave, "focusLeave"),
    ] {
        same(
            make(FocusWithin {
                id: "form".into(),
                related_target: None,
                target: Some("name".into()),
            }),
            json!({"type":kind, "id":"form", "target":"name", "relatedTarget":null}),
        );
    }
    for (direction, name) in [
        (SelectionDirection::None, "none"),
        (SelectionDirection::Forward, "forward"),
        (SelectionDirection::Backward, "backward"),
    ] {
        same(
            Event::SelectionChange(SelectionChange {
                direction,
                end: 4,
                id: "field".into(),
                start: 1,
            }),
            json!({"type":"selectionChange", "id":"field", "start":1_usize, "end":4_usize,
                "direction":name}),
        );
    }
}

#[test]
fn text_client_events_are_what_the_client_built() {
    same(
        Event::TextCommand(TextCommand {
            anchor: Some(1),
            command: "setSelection",
            extend: false,
            focus: Some(3),
            id: "editor".into(),
            text: None,
        }),
        json!({"type":"textCommand", "id":"editor", "command":"setSelection", "extend":false,
            "anchor":1_usize, "focus":3_usize}),
    );
    same(
        Event::TextCommand(TextCommand {
            anchor: None,
            command: "insertText",
            extend: true,
            focus: None,
            id: "editor".into(),
            text: Some("x".into()),
        }),
        json!({"type":"textCommand", "id":"editor", "command":"insertText", "extend":true,
            "text":"x"}),
    );
    for cursor in [Some([1_usize, 2]), None] {
        same(
            Event::Composition(Composition {
                cursor,
                id: "editor".into(),
                text: "かな".into(),
            }),
            json!({"type":"composition", "id":"editor", "text":"かな", "cursor":cursor}),
        );
    }
}

#[test]
fn drags_from_other_apps_are_what_the_tree_built() {
    same(
        Event::FileDragEnter(FileDragEnter {
            id: "drop".into(),
            paths: vec!["C:\\a.txt".into()],
        }),
        json!({"type":"fileDragEnter", "id":"drop", "paths":["C:\\a.txt"]}),
    );
    same(
        Event::FileDrop(FileDrop {
            id: Some("drop".into()),
            paths: vec!["/a".into(), "/b".into()],
            x: 1.5,
            y: 2.0,
        }),
        json!({"type":"fileDrop", "id":"drop", "paths":["/a", "/b"], "x":1.5, "y":2.0}),
    );
    same(
        Event::FileDrop(FileDrop {
            id: None,
            paths: vec![],
            x: 1.5,
            y: 2.0,
        }),
        json!({"type":"fileDrop", "paths":[], "x":1.5, "y":2.0}),
    );
    same(
        Event::DataDragEnter(DataDragEnter {
            effects: vec!["copy", "link"],
            id: "drop".into(),
            types: vec!["text", "urls"],
            x: 3.0,
            y: 4.0,
        }),
        json!({"type":"dataDragEnter", "id":"drop", "effects":["copy", "link"],
            "types":["text", "urls"], "x":3.0, "y":4.0}),
    );
    same(
        Event::DataDragOver(DataDragOver {
            id: "drop".into(),
            x: 3.0,
            y: 4.0,
        }),
        json!({"type":"dataDragOver", "id":"drop", "x":3.0, "y":4.0}),
    );
    let rgba = [1_u8, 2, 3, 255, 4, 5, 6, 255];
    let base64 = crate::byte_handles::event_value(&rgba, false);
    same(
        Event::DataDrop(DataDrop {
            effect: "copy",
            id: "drop".into(),
            image: Some(pixels(&rgba)),
            paths: Some(vec!["/a".into()]),
            text: Some("t".into()),
            urls: Some(vec!["https://a".into()]),
            x: 3.0,
            y: 4.0,
        }),
        json!({"type":"dataDrop", "id":"drop", "effect":"copy", "x":3.0, "y":4.0,
            "text":"t", "urls":["https://a"], "paths":["/a"],
            "image":{"width":2_usize, "height":1_usize, "rgba":base64}}),
    );
    same(
        Event::DataDrop(DataDrop {
            effect: "move",
            id: "drop".into(),
            image: None,
            paths: None,
            text: None,
            urls: None,
            x: 3.0,
            y: 4.0,
        }),
        json!({"type":"dataDrop", "id":"drop", "effect":"move", "x":3.0, "y":4.0}),
    );
    same(
        Event::Paste(Paste {
            files: None,
            id: "field".into(),
            image: Some(pixels(&rgba)),
            text: None,
        }),
        json!({"type":"paste", "id":"field",
            "image":{"width":2_usize, "height":1_usize, "rgba":base64}}),
    );
    same(
        Event::Paste(Paste {
            files: Some(vec!["/a".into()]),
            id: "field".into(),
            image: None,
            text: None,
        }),
        json!({"type":"paste", "id":"field", "files":["/a"]}),
    );
    same(
        Event::Paste(Paste {
            files: None,
            id: "field".into(),
            image: None,
            text: Some("pasted".into()),
        }),
        json!({"type":"paste", "id":"field", "text":"pasted"}),
    );
}

#[test]
fn tree_reports_are_what_the_tree_built() {
    same(
        Event::MotionComplete(MotionComplete {
            id: "panel".into(),
            property: "opacity".into(),
        }),
        json!({"type":"motionComplete", "id":"panel", "property":"opacity"}),
    );
    same(
        Event::MotionSettled(MotionSettled {
            id: "panel".into(),
            key: 9,
        }),
        json!({"type":"motionSettled", "id":"panel", "key":9_u64}),
    );
    same(
        Event::ImageError(ImageError {
            id: "img".into(),
            message: "404".into(),
            src: "https://a/b.png".into(),
        }),
        json!({"type":"imageError", "id":"img", "src":"https://a/b.png", "message":"404"}),
    );
    same(
        Event::ImageLoad(ImageLoad {
            height: 20,
            id: "img".into(),
            src: "a.png".into(),
            width: 30,
        }),
        json!({"type":"imageLoad", "id":"img", "src":"a.png", "width":30_u32, "height":20_u32}),
    );
    for key in [Some("row-3".to_string()), None] {
        same(
            Event::VirtualListFocus(VirtualListFocus {
                id: "list".into(),
                key: key.clone(),
            }),
            json!({"type":"virtualListFocus", "id":"list", "key":key}),
        );
    }
    same(
        Event::VirtualListLayout(VirtualListRows {
            id: "list".into(),
            items: vec![
                RowHeight {
                    height: f64::from(41.3_f32),
                    key: "a".into(),
                },
                RowHeight {
                    height: 20.0,
                    key: "b".into(),
                },
            ],
        }),
        json!({"type":"virtualListLayout", "id":"list", "items":[
            {"key":"a", "height":41.3_f32}, {"key":"b", "height":20.0}
        ]}),
    );
    for smooth in [false, true] {
        let mut legacy =
            json!({"type":"virtualListScrollToItem", "id":"list", "index":3_usize, "offset":5.0});
        if smooth {
            legacy["smooth"] = json!(true);
        }
        same(
            Event::VirtualListScrollToItem(VirtualListScrollToItem {
                id: "list".into(),
                index: 3,
                offset: 5.0,
                smooth,
            }),
            legacy,
        );
    }
    same(
        Event::Highlight(Highlight {
            case_sensitive: true,
            id: "doc".into(),
            match_count: 4,
            query: "fn".into(),
            whole_word: false,
        }),
        json!({"type":"highlight", "id":"doc", "query":"fn", "caseSensitive":true,
            "wholeWord":false, "matchCount":4_usize}),
    );
    same(
        Event::AccessibleAction(AccessibleAction {
            action: "click",
            id: "chart".into(),
            node: "bar-1".into(),
            value: None,
        }),
        json!({"type":"accessibleAction", "id":"chart", "node":"bar-1", "action":"click"}),
    );
    same(
        Event::AccessibleAction(AccessibleAction {
            action: "setValue",
            id: "chart".into(),
            node: "zoom".into(),
            value: Some(ActionValue::Number(5.0)),
        }),
        json!({"type":"accessibleAction", "id":"chart", "node":"zoom", "action":"setValue",
            "value":5.0}),
    );
    same(
        Event::AccessibleAction(AccessibleAction {
            action: "setValue",
            id: "field".into(),
            node: "field".into(),
            value: Some(ActionValue::Text("typed".into())),
        }),
        json!({"type":"accessibleAction", "id":"field", "node":"field", "action":"setValue",
            "value":"typed"}),
    );
}

#[test]
fn window_events_are_what_the_runtime_built() {
    same(
        crate::protocol::error("bad \"thing\""),
        json!({"type":"error", "message":"bad \"thing\""}),
    );
    same(
        crate::protocol::fatal_error("gone"),
        json!({"type":"error", "message":"gone", "fatal":true}),
    );
    same(
        crate::protocol::nonfatal_error("corners"),
        json!({"type":"error", "message":"corners", "fatal":false}),
    );
    for handle in [Some("0x1a2b".to_string()), None] {
        same(
            Event::Ready(Ready {
                handle: handle.clone(),
            }),
            json!({"type":"ready", "handle":handle}),
        );
    }
    same(
        Event::Frame(Frame { frames: 42 }),
        json!({"type":"frame", "frames":42_u64}),
    );
    same(
        Event::Fullscreen(Fullscreen { fullscreen: true }),
        json!({"type":"fullscreen", "fullscreen":true}),
    );
    same(
        Event::WindowState(WindowState {
            fullscreen: false,
            height: 760.0,
            maximized: true,
            physical: true,
            width: 1120.5,
            x: -8.0,
            y: 0.25,
        }),
        json!({"type":"windowState", "x":-8.0, "y":0.25, "physical":true, "width":1120.5,
            "height":760.0, "maximized":true, "fullscreen":false}),
    );
    same(
        Event::Zoom(Zoom { zoom: 1.25 }),
        json!({"type":"zoom", "zoom":1.25}),
    );
    same(
        Event::WindowChange(WindowChange {
            change: "move",
            x: Some(-1920),
            y: Some(10),
        }),
        json!({"type":"windowChange", "change":"move", "x":-1920_i32, "y":10_i32}),
    );
    same(
        Event::WindowChange(WindowChange {
            change: "minimize",
            x: None,
            y: None,
        }),
        json!({"type":"windowChange", "change":"minimize"}),
    );
    same(
        Event::WindowFocus(WindowFocus::new(true)),
        json!({"type":"windowFocus", "focused":true}),
    );
    same(
        Event::WindowFocus(WindowFocus {
            focused: false,
            pointer_target: Some("menu-anchor".into()),
            to: Some("dock".into()),
        }),
        json!({"type":"windowFocus", "focused":false, "to":"dock", "pointerTarget":"menu-anchor"}),
    );
    same(
        Event::TransparencyEffects(TransparencyEffects { enabled: false }),
        json!({"type":"transparencyEffects", "enabled":false}),
    );
    same(
        Event::Menu(MenuChoice { id: "open".into() }),
        json!({"type":"menu", "id":"open"}),
    );
}

#[test]
fn keys_before_the_tree_are_what_the_runtime_built() {
    same(
        Event::Keyboard(Keyboard {
            alt_key: false,
            code: "KeyK".into(),
            ctrl_key: true,
            id: Some("field".into()),
            key: "k".into(),
            meta_key: false,
            phase: "down",
            repeat: false,
            shift_key: false,
            shortcut: Some("Ctrl+Л".into()),
            shortcut_fallback: Some("Ctrl+K".into()),
        }),
        json!({"type":"keyboard", "phase":"down", "id":"field", "key":"k", "code":"KeyK",
            "repeat":false, "ctrlKey":true, "altKey":false, "shiftKey":false, "metaKey":false,
            "shortcut":"Ctrl+Л", "shortcutFallback":"Ctrl+K"}),
    );
    same(
        Event::Keyboard(Keyboard {
            alt_key: true,
            code: "AltLeft".into(),
            ctrl_key: false,
            id: None,
            key: "Alt".into(),
            meta_key: false,
            phase: "up",
            repeat: true,
            shift_key: false,
            shortcut: None,
            shortcut_fallback: None,
        }),
        json!({"type":"keyboard", "phase":"up", "id":null, "key":"Alt", "code":"AltLeft",
            "repeat":true, "ctrlKey":false, "altKey":true, "shiftKey":false, "metaKey":false}),
    );
    for text in [Some("a".to_string()), None] {
        let mut legacy = json!({"type":"textKey", "id":"editor", "phase":"down", "key":"a",
            "code":"KeyA", "repeat":false, "ctrlKey":false, "altKey":false, "shiftKey":false,
            "metaKey":true});
        if let Some(text) = &text {
            legacy["text"] = text.clone().into();
        }
        same(
            Event::TextKey(TextKey {
                alt_key: false,
                code: "KeyA".into(),
                ctrl_key: false,
                id: "editor".into(),
                key: "a".into(),
                meta_key: true,
                phase: "down",
                repeat: false,
                shift_key: false,
                text,
            }),
            legacy,
        );
    }
    for (fallback, modal, raw_keys) in [
        (None, false, false),
        (Some("Ctrl+K"), true, false),
        (Some("Ctrl+K"), false, true),
        (None, true, true),
    ] {
        let mut legacy = json!({"type":"shortcut", "shortcut":"Ctrl+Л"});
        if let Some(fallback) = fallback {
            legacy["fallback"] = fallback.into();
        }
        if modal {
            legacy["modal"] = true.into();
        }
        if raw_keys {
            legacy["rawKeys"] = true.into();
        }
        same(
            Event::Shortcut(Shortcut {
                fallback: fallback.map(str::to_string),
                modal,
                raw_keys,
                shortcut: "Ctrl+Л".into(),
            }),
            legacy,
        );
    }
}

fn forced() -> ForcedColors {
    ForcedColors {
        button_face: "#000001".into(),
        button_text: "#000002".into(),
        canvas: "#000003".into(),
        canvas_text: "#000004".into(),
        gray_text: "#000005".into(),
        highlight: "#000006".into(),
        highlight_text: "#000007".into(),
        link_text: "#000008".into(),
    }
}

fn legacy_forced() -> Value {
    json!({"buttonFace":"#000001", "buttonText":"#000002", "canvas":"#000003",
        "canvasText":"#000004", "grayText":"#000005", "highlight":"#000006",
        "highlightText":"#000007", "linkText":"#000008"})
}

#[test]
fn system_settings_are_what_the_runtime_built() {
    same(
        Event::SystemAppearance(SystemAppearance {
            accent_color: Some("#0078d4".into()),
            color_scheme: "dark",
        }),
        json!({"type":"systemAppearance", "colorScheme":"dark", "accentColor":"#0078d4"}),
    );
    same(
        Event::SystemAppearance(SystemAppearance {
            accent_color: None,
            color_scheme: "light",
        }),
        json!({"type":"systemAppearance", "colorScheme":"light"}),
    );
    same(
        Event::Environment(Environment {
            font_scale: f64::from(1.15_f32),
            forced_colors: Some(forced()),
            high_contrast: true,
            pointer: "coarse",
            reduced_motion: false,
        }),
        json!({"type":"environment", "fontScale":1.15_f32, "reducedMotion":false,
            "pointer":"coarse", "highContrast":true, "forcedColors":legacy_forced()}),
    );
    same(
        Event::Environment(Environment {
            font_scale: 1.0,
            forced_colors: None,
            high_contrast: false,
            pointer: "fine",
            reduced_motion: true,
        }),
        json!({"type":"environment", "fontScale":1.0_f32, "reducedMotion":true,
            "pointer":"fine", "highContrast":false}),
    );
    same(
        Event::SystemMedia(SystemMediaAction {
            action: "seek".into(),
            time: Some(12.5),
        }),
        json!({"type":"systemMedia", "action":"seek", "time":12.5}),
    );
    same(
        Event::SystemMedia(SystemMediaAction {
            action: "play".into(),
            time: None,
        }),
        json!({"type":"systemMedia", "action":"play"}),
    );
}

#[test]
fn request_answers_are_what_the_runtime_built() {
    same(
        Event::PopupMenu(PopupMenuAnswer {
            error: None,
            id: Some("copy".into()),
            request_id: "r".into(),
            supported: true,
        }),
        json!({"type":"popupMenu", "requestId":"r", "id":"copy", "supported":true}),
    );
    same(
        Event::PopupMenu(PopupMenuAnswer {
            error: Some("no menu".into()),
            id: None,
            request_id: "r".into(),
            supported: false,
        }),
        json!({"type":"popupMenu", "requestId":"r", "id":null, "supported":false,
            "error":"no menu"}),
    );
    same(
        Event::CanvasPixels(CanvasPixels {
            error: None,
            request_id: "r".into(),
            rgba: Some(vec![9_u8; 7].into()),
        }),
        json!({"type":"canvasPixels", "requestId":"r",
            "rgba":crate::byte_handles::event_value(&[9; 7], false)}),
    );
    same(
        Event::CanvasPixels(CanvasPixels {
            error: Some("no canvas".into()),
            request_id: "r".into(),
            rgba: None,
        }),
        json!({"type":"canvasPixels", "requestId":"r", "error":"no canvas"}),
    );
    for error in [Some("disk full".to_string()), None] {
        let mut legacy = json!({"type":"captured", "requestId":"r", "path":"C:\\shot.png"});
        if let Some(error) = &error {
            legacy["error"] = error.clone().into();
        }
        same(
            Event::Captured(Captured {
                error,
                path: "C:\\shot.png".into(),
                request_id: "r".into(),
            }),
            legacy,
        );
    }
    same(
        Event::MotionAdvanced(MotionAdvanced {
            active_motions: 2,
            error: None,
            milliseconds: 16.5,
            request_id: "r".into(),
        }),
        json!({"type":"motionAdvanced", "requestId":"r", "milliseconds":16.5,
            "activeMotions":2_usize}),
    );
    same(
        Event::MotionAdvanced(MotionAdvanced {
            active_motions: 0,
            error: Some("motionAdvance milliseconds must be finite and between 0 and 60000"),
            milliseconds: -1.0,
            request_id: "r".into(),
        }),
        json!({"type":"motionAdvanced", "requestId":"r", "milliseconds":-1.0,
            "activeMotions":0_usize,
            "error":"motionAdvance milliseconds must be finite and between 0 and 60000"}),
    );
    same(
        Event::DragOut(DragOut {
            effect: "copy",
            error: None,
            request_id: "r".into(),
            supported: true,
        }),
        json!({"type":"dragOut", "requestId":"r", "effect":"copy", "supported":true}),
    );
    same(
        Event::DragOut(DragOut {
            effect: "none",
            error: Some("no window".into()),
            request_id: "r".into(),
            supported: false,
        }),
        json!({"type":"dragOut", "requestId":"r", "effect":"none", "supported":false,
            "error":"no window"}),
    );
    same(
        Event::Selection(SelectionAnswer {
            anchor: 1,
            direction: Some(SelectionDirection::Backward),
            end: Some(3),
            focus: 3,
            request_id: "r".into(),
            start: Some(1),
            target: Some("field".into()),
        }),
        json!({"type":"selection", "requestId":"r", "target":"field", "anchor":1_usize,
            "focus":3_usize, "start":1_usize, "end":3_usize, "direction":"backward"}),
    );
    same(
        Event::Selection(SelectionAnswer {
            anchor: 0,
            direction: None,
            end: None,
            focus: 0,
            request_id: "r".into(),
            start: None,
            target: None,
        }),
        json!({"type":"selection", "requestId":"r", "target":null, "anchor":0_usize,
            "focus":0_usize}),
    );
}

#[test]
fn service_answers_are_what_the_runtime_built() {
    let base = json!({"type":"clipboard", "requestId":"r", "supported":true});
    let with = |field: &str, value: Value| {
        let mut event = base.clone();
        event[field] = value;
        event
    };
    let answer = |change: fn(&mut ClipboardAnswer)| {
        let mut answer = ClipboardAnswer {
            error: None,
            files: None,
            html: None,
            image: None,
            request_id: "r".into(),
            supported: true,
            text: None,
        };
        change(&mut answer);
        Event::Clipboard(answer)
    };
    same(answer(|_| {}), base.clone());
    same(
        answer(|a| a.text = Some("t".into())),
        with("text", json!("t")),
    );
    same(
        answer(|a| a.html = Some("<b>h</b>".into())),
        with("html", json!("<b>h</b>")),
    );
    same(
        answer(|a| a.files = Some(vec!["/a".into()])),
        with("files", json!(["/a"])),
    );
    same(
        answer(|a| a.image = Some(pixels(&[0; 8]))),
        with(
            "image",
            json!({"width":2_usize, "height":1_usize,
                "rgba":crate::byte_handles::event_value(&[0; 8], false)}),
        ),
    );
    same(
        answer(|a| a.error = Some("bad".into())),
        with("error", json!("bad")),
    );
    same(
        answer(|a| {
            a.supported = false;
            a.error = Some("no display".into());
        }),
        json!({"type":"clipboard", "requestId":"r", "supported":false, "error":"no display"}),
    );
    same(
        Event::ClipboardChange(ClipboardChange {
            error: None,
            supported: true,
        }),
        json!({"type":"clipboardChange", "supported":true}),
    );
    same(
        Event::ClipboardChange(ClipboardChange {
            error: Some("gone".into()),
            supported: false,
        }),
        json!({"type":"clipboardChange", "supported":false, "error":"gone"}),
    );
    same(
        Event::FileDialog(FileDialogAnswer {
            error: None,
            paths: vec!["/a b".into()],
            request_id: "r".into(),
        }),
        json!({"type":"fileDialog", "requestId":"r", "paths":["/a b"]}),
    );
    same(
        Event::FileDialog(FileDialogAnswer {
            error: Some("no portal".into()),
            paths: vec![],
            request_id: "r".into(),
        }),
        json!({"type":"fileDialog", "requestId":"r", "paths":[], "error":"no portal"}),
    );
    for (supported, error) in [(true, None), (false, None), (true, Some("denied"))] {
        let mut legacy = json!({"type":"share", "requestId":"r", "supported":true});
        if !supported {
            legacy["supported"] = json!(false);
        }
        if let Some(error) = error {
            legacy["error"] = json!(error);
        }
        same(
            Event::Share(ShareAnswer {
                error: error.map(str::to_string),
                request_id: "r".into(),
                supported,
            }),
            legacy,
        );
    }
}

#[test]
fn screens_are_what_the_runtime_built() {
    let screen = |primary: bool, name: Option<&str>| Screen {
        height: 1080,
        name: name.map(str::to_string),
        primary,
        scale: 1.5,
        width: 1920,
        work_area: ScreenRect {
            height: 1032,
            width: 1920,
            x: 0,
            y: 0,
        },
        x: -1920,
        y: 0,
    };
    let legacy_screen = |primary: bool, name: Option<&str>| {
        json!({
            "name": name,
            "x": -1920_i32, "y": 0_i32, "width": 1920_u32, "height": 1080_u32,
            "workArea": {"x": 0_i32, "y": 0_i32, "width": 1920_i32, "height": 1032_i32},
            "scale": 1.5,
            "primary": primary,
        })
    };
    let screens = vec![screen(true, Some("\\\\.\\DISPLAY1")), screen(false, None)];
    let legacy_screens = json!([
        legacy_screen(true, Some("\\\\.\\DISPLAY1")),
        legacy_screen(false, None)
    ]);
    same(
        Event::Screens(ScreensAnswer {
            cursor: Some(ScreenPoint { x: -5, y: 7 }),
            request_id: "r".into(),
            screens: screens.clone(),
            window_screen: Some(1),
        }),
        json!({"type":"screens", "requestId":"r", "screens":legacy_screens,
            "cursor":{"x":-5_i32, "y":7_i32}, "windowScreen":1_usize}),
    );
    same(
        Event::Screens(ScreensAnswer {
            cursor: None,
            request_id: "r".into(),
            screens: vec![],
            window_screen: None,
        }),
        json!({"type":"screens", "requestId":"r", "screens":[], "cursor":null,
            "windowScreen":null}),
    );
    same(
        Event::ScreensChange(ScreensChange { screens }),
        json!({"type":"screensChange", "screens":legacy_screens}),
    );
}

#[test]
fn event_bytes_go_out_as_handles_for_a_host_that_takes_them() {
    let rgba: Arc<[u8]> = Arc::from(&[1_u8, 2, 3, 4][..]);
    let event = Event::CanvasPixels(CanvasPixels {
        error: None,
        request_id: "r".into(),
        rgba: Some(rgba.clone().into()),
    });
    let written: Value =
        serde_json::from_slice(&event.json_bytes(Envelope::default(), true)).unwrap();
    let handle = u32::try_from(written["rgba"]["handle"].as_u64().unwrap()).unwrap();
    assert_eq!(crate::byte_handles::get(handle).unwrap(), rgba);
    assert_eq!(
        written,
        json!({"type":"canvasPixels", "requestId":"r", "rgba":{"handle":handle, "length":4}})
    );
    assert!(crate::byte_handles::release(handle));
}

#[test]
fn an_event_that_has_a_window_key_keeps_the_envelopes() {
    // A JSON event that names a window itself takes the envelope's, as an insert did.
    let event = Event::Json(json!({"type":"custom", "window":"own", "z":1}));
    let envelope = Envelope {
        window: Some("w"),
        held_at: None,
    };
    assert_eq!(
        String::from_utf8(event.json_bytes(envelope, false)).unwrap(),
        json!({"type":"custom", "window":"w", "z":1}).to_string()
    );
}
