//! Text clients (`tree/text_client.rs`): an editor the app draws gets typing, the IME's
//! composition, editing commands and the clipboard as events, and the IME's candidate window
//! goes to the caret it reports.
use super::*;
use crate::runtime::{
    KeyInput, ShortcutKey, clipboard_shortcut_action, holds_for_js, hotkeys::Hotkeys, key_name,
    key_press, raw_key_down, raw_key_up,
};
use crate::tree::{EditAction, TextClipboard};
use winit::event::{Ime, WindowEvent};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

/// A text client at the top of a scroll area that scrolls, and a button after it.
fn document(client: serde_json::Value) -> Node {
    serde_json::from_value(json!({"id":"root","kind":"window","children":[
        {"id":"scroller","kind":"scroll","style":{"width":320,"height":100},"children":[
            {"id":"editor","kind":"view","focusTarget":true,"textClient":client,
                "style":{"width":300,"height":80,"shrink":0},"children":[]},
            {"id":"below","kind":"view","style":{"width":300,"height":400,"shrink":0},"children":[]}
        ]},
        {"id":"after","kind":"button","text":"After","children":[]}
    ]}))
    .unwrap()
}

fn editor(client: serde_json::Value) -> Tree {
    let mut tree = Tree::new(document(client));
    tree.compute(400.0, 300.0).unwrap();
    let _ = tree.focus("editor");
    tree.take_interaction_events();
    tree
}

fn command(name: &str, extend: bool) -> serde_json::Value {
    json!({"type":"textCommand", "id":"editor", "command":name, "extend":extend})
}

struct Board {
    held: Option<String>,
}

impl TextClipboard for Board {
    fn text(&mut self) -> Option<String> {
        self.held.clone()
    }
    fn set_text(&mut self, text: String) -> bool {
        self.held = Some(text);
        true
    }
}

#[test]
fn a_text_client_takes_typing_and_keys_as_input_and_commands() {
    let mut tree = editor(json!({"multiline":true}));
    assert_eq!(
        tree.type_text("é"),
        vec![json!({"type":"textInput", "id":"editor", "text":"é"})]
    );
    for (key, name, extend) in [
        ("ArrowLeft", "moveLeft", false),
        ("ShiftArrowLeft", "moveLeft", true),
        ("ShiftWordRight", "moveWordRight", true),
        ("Home", "moveLineStart", false),
        ("ShiftModEnd", "moveDocumentEnd", true),
        ("PageDown", "movePageDown", false),
        ("Backspace", "deleteBackward", false),
        ("WordDelete", "deleteWordForward", false),
        ("Enter", "insertParagraph", false),
        ("ShiftEnter", "insertLineBreak", false),
        ("SelectAll", "selectAll", false),
        ("Undo", "undo", false),
        ("Redo", "redo", false),
    ] {
        assert_eq!(tree.key(key), vec![command(name, extend)], "{key}");
    }
    // Its keys are its own: Page Down moved nothing around it.
    assert_eq!(tree.entries["scroller"].scroll, 0.0);
    assert_eq!(tree.focused.as_deref(), Some("editor"));
    // Tab moves focus on unless the client takes it.
    assert!(
        tree.key("Tab")
            .iter()
            .all(|event| event.kind() != "textCommand")
    );
    assert_eq!(tree.focused.as_deref(), Some("after"));

    let mut tree = editor(json!({"tab":true}));
    assert_eq!(tree.key("Tab"), vec![command("insertTab", false)]);
    assert_eq!(tree.key("ShiftTab"), vec![command("insertBacktab", false)]);
    assert_eq!(tree.focused.as_deref(), Some("editor"));
}

#[test]
fn a_read_only_text_client_moves_and_copies_but_takes_no_edit() {
    let mut tree = editor(json!({"readOnly":true}));
    assert!(tree.type_text("x").is_empty());
    assert!(tree.key("Backspace").is_empty());
    assert!(tree.key("Enter").is_empty());
    assert_eq!(tree.key("ArrowRight"), vec![command("moveRight", false)]);
    let mut board = Board {
        held: Some("pasted".into()),
    };
    assert_eq!(
        tree.clipboard_edit(EditAction::Copy, &mut board),
        Some(vec![command("copy", false).into()])
    );
    assert_eq!(
        tree.clipboard_edit(EditAction::Cut, &mut board),
        Some(vec![])
    );
    assert_eq!(
        tree.clipboard_edit(EditAction::Paste, &mut board),
        Some(vec![])
    );
    assert!(!ime_allowed_for_node(Some(&tree.entries["editor"].node)));
}

#[test]
fn copy_cut_and_paste_are_commands_paste_with_the_clipboards_text() {
    let mut tree = editor(json!({}));
    assert!(ime_allowed_for_node(Some(&tree.entries["editor"].node)));
    let mut board = Board {
        held: Some("one\r\ntwo\rthree".into()),
    };
    assert_eq!(
        tree.clipboard_edit(EditAction::Paste, &mut board),
        Some(vec![
            json!({"type":"textCommand", "id":"editor", "command":"paste", "extend":false,
                "text":"one\ntwo\nthree"})
            .into()
        ])
    );
    assert_eq!(
        tree.clipboard_edit(EditAction::Cut, &mut board),
        Some(vec![command("cut", false).into()])
    );
    assert_eq!(
        board.held.as_deref(),
        Some("one\r\ntwo\rthree"),
        "the app writes what it copies"
    );
    // A clipboard without text: the host pastes what else it holds.
    let mut empty = Board { held: None };
    assert_eq!(tree.clipboard_edit(EditAction::Paste, &mut empty), None);
}

#[test]
fn the_ime_composes_in_a_text_client_and_commits_there_when_focus_leaves() {
    let mut tree = editor(json!({}));
    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "にほ", Some(("に".len(), "にほ".len())));
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"composition", "id":"editor", "text":"にほ", "cursor":[1, 2]})]
    );
    assert!(tree.ime_active());
    assert!(
        tree.key("Backspace").is_empty(),
        "the IME's key, not the client's"
    );
    tree.ime_preedit("editor", "", None);
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"composition", "id":"editor", "text":"", "cursor":null})]
    );
    assert_eq!(
        tree.ime_commit("editor", "日本"),
        vec![json!({"type":"textInput", "id":"editor", "text":"日本"})]
    );

    tree.ime_preedit("editor", "か", None);
    tree.take_interaction_events();
    let blurred = tree.focus("after");
    let mut events = tree.blur_events(blurred);
    events.extend(tree.take_interaction_events());
    // The composition ends, then what it showed is typed, as the client's docs promise.
    assert_eq!(
        events,
        vec![
            json!({"type":"composition", "id":"editor", "text":"", "cursor":null}),
            json!({"type":"textInput", "id":"editor", "text":"か"}),
            json!({"type":"blur", "id":"editor"}),
            json!({"type":"focus", "id":"after"}),
        ]
    );
    assert!(
        tree.take_ime_discard(),
        "the platform's IME drops what was committed for it"
    );
    assert!(!tree.take_ime_discard(), "once");
    // Back in the client, what the IME still sends of that composition is not typed again.
    tree.focus("editor");
    tree.take_interaction_events();
    tree.ime_preedit("editor", "か", None);
    assert!(tree.take_interaction_events().is_empty());
    assert!(tree.ime_commit("editor", "か").is_empty());
    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "や", None);
    assert_eq!(tree.take_interaction_events().len(), 1);
}

#[test]
fn the_ime_candidate_window_goes_to_the_text_clients_caret() {
    let mut tree = editor(json!({"caret":{"x":30, "y":8, "width":2, "height":20}}));
    let rect = tree.entries["editor"].rect;
    let area = tree.ime_cursor_area().unwrap();
    assert_eq!(
        (area.x0, area.y0, area.width(), area.height()),
        (rect.x0 + 30.0, rect.y0 + 8.0, 2.0, 20.0)
    );
    // Scrolled with the area holding it, it is where the caret now shows.
    tree.pointer_move(rect.x0 + 10.0, rect.y0 + 10.0);
    tree.wheel(30.0);
    tree.advance_motion(tree.motion_time_ms() + 1_000.0);
    let scroll = tree.entries["scroller"].scroll;
    assert!(scroll > 0.0, "the area scrolled");
    let area = tree.ime_cursor_area().unwrap();
    assert_eq!(area.y0, rect.y0 - scroll + 8.0);
    let mut without = editor(json!({}));
    assert_eq!(without.ime_cursor_area(), None);
}

#[test]
fn a_read_only_client_lets_tab_move_focus_and_ctrl_tab_leaves_one_that_takes_tab() {
    let mut tree = editor(json!({"tab":true, "readOnly":true}));
    let events = tree.key("Tab");
    assert!(events.iter().all(|event| event.kind() != "textCommand"));
    assert_eq!(tree.focused.as_deref(), Some("after"), "Tab moved on");

    let mut tree = editor(json!({"tab":true}));
    assert_eq!(tree.key("Tab"), vec![command("insertTab", false)]);
    assert!(
        tree.key("ModTab")
            .iter()
            .all(|event| event.kind() != "textCommand")
    );
    assert_eq!(tree.focused.as_deref(), Some("after"), "Ctrl+Tab left it");
    tree.focus("editor");
    tree.key("ShiftModTab");
    assert_ne!(
        tree.focused.as_deref(),
        Some("editor"),
        "Ctrl+Shift+Tab left it backwards"
    );
}

#[test]
fn typing_drops_control_characters_but_line_breaks_and_tabs() {
    let mut tree = editor(json!({"multiline":true}));
    assert_eq!(
        tree.type_text("a\u{1b}b\u{7f}\tc\n\u{8}"),
        vec![json!({"type":"textInput", "id":"editor", "text":"ab\tc\n"})]
    );
    assert!(tree.type_text("\u{1b}").is_empty(), "nothing left to type");
}

#[test]
fn the_imes_cursor_is_sent_in_order_whichever_end_it_gives_first() {
    let mut tree = editor(json!({}));
    tree.ime_enabled("editor");
    // にほん: its caret from after ほ back to after に, in bytes.
    tree.ime_preedit("editor", "にほん", Some(("にほ".len(), "に".len())));
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"composition", "id":"editor", "text":"にほん", "cursor":[1, 2]})]
    );
}

#[test]
fn a_cancelled_composition_ends_and_what_the_ime_still_sends_of_it_is_dropped() {
    let mut tree = editor(json!({}));
    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "か", None);
    tree.take_interaction_events();
    tree.ime_cancel();
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"composition", "id":"editor", "text":"", "cursor":null})]
    );
    assert!(!tree.ime_active());
    tree.ime_preedit("editor", "か", None);
    assert!(tree.take_interaction_events().is_empty(), "its preedit");
    assert!(tree.ime_commit("editor", "か").is_empty(), "its commit");
    // The next composition is the user's again.
    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "や", None);
    assert_eq!(tree.take_interaction_events().len(), 1);
}

#[test]
fn the_app_commits_or_cancels_the_composition_and_the_ime_lets_go_of_it() {
    let mut tree = editor(json!({}));
    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "にほん", None);
    tree.take_interaction_events();
    assert_eq!(
        tree.end_composition(true),
        vec![
            json!({"type":"composition", "id":"editor", "text":"", "cursor":null}),
            json!({"type":"textInput", "id":"editor", "text":"にほん"}),
        ]
    );
    assert!(tree.take_ime_discard());
    assert!(
        tree.ime_commit("editor", "にほん").is_empty(),
        "the IME's own commit of it is not typed again"
    );
    assert!(
        tree.end_composition(true).is_empty(),
        "nothing composes now"
    );

    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "か", None);
    tree.take_interaction_events();
    assert!(tree.end_composition(false).is_empty());
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"composition", "id":"editor", "text":"", "cursor":null})]
    );
    assert!(tree.take_ime_discard());
    assert!(tree.ime_commit("editor", "か").is_empty());
}

#[test]
fn a_press_inside_the_client_commits_the_composition_before_its_pointer_down() {
    let mut tree = editor(json!({}));
    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "か", None);
    tree.take_interaction_events();
    let rect = tree.entries["editor"].rect;
    tree.pointer_move(rect.x0 + 40.0, rect.y0 + 20.0);
    let events = tree.pointer_down();
    let committed: [Event; 2] = [
        json!({"type":"composition", "id":"editor", "text":"", "cursor":null}).into(),
        json!({"type":"textInput", "id":"editor", "text":"か"}).into(),
    ];
    assert_eq!(events[..2], committed);
    assert!(!tree.ime_active());
    assert_eq!(tree.focused.as_deref(), Some("editor"));
}

#[test]
fn alt_with_a_letter_types_into_a_text_client_as_into_a_field() {
    let mut tree = editor(json!({}));
    let b = ShortcutKey {
        key: Key::Character("b".into()),
        fallback: None,
    };
    let events = key_press(
        &mut tree,
        &Hotkeys::default(),
        &b,
        ModifiersState::ALT,
        false,
        Some("b"),
    );
    assert!(events.contains(&Event::from(
        json!({"type":"textInput", "id":"editor", "text":"b"})
    )));
}

#[test]
fn the_imes_input_to_a_text_client_holds_its_frame_for_the_apps_answer() {
    let mut tree = editor(json!({}));
    let ime = WindowEvent::Ime(Ime::Commit("か".into()));
    assert!(holds_for_js(&ime, &tree), "the app draws what it typed");
    tree.focus("after");
    assert!(!holds_for_js(&ime, &tree), "native draws a field's");
}

#[test]
fn the_platforms_keys_name_the_clients_commands() {
    let mut tree = editor(json!({"multiline":true}));
    let name = |key: Key, modifiers, mac| key_name(&key, modifiers, mac);
    let (cmd, ctrl, alt, shift) = (
        ModifiersState::SUPER,
        ModifiersState::CONTROL,
        ModifiersState::ALT,
        ModifiersState::SHIFT,
    );
    let arrow = Key::Named;
    let letter = |value: &str| Key::Character(value.into());
    for (key, modifiers, mac, command_name, extend) in [
        // macOS: Cmd for the line's and text's ends, Option for words.
        (
            arrow(NamedKey::ArrowLeft),
            cmd,
            true,
            "moveLineStart",
            false,
        ),
        (
            arrow(NamedKey::ArrowRight),
            cmd | shift,
            true,
            "moveLineEnd",
            true,
        ),
        (
            arrow(NamedKey::ArrowUp),
            cmd,
            true,
            "moveDocumentStart",
            false,
        ),
        (
            arrow(NamedKey::ArrowDown),
            cmd | shift,
            true,
            "moveDocumentEnd",
            true,
        ),
        (arrow(NamedKey::ArrowLeft), alt, true, "moveWordLeft", false),
        (
            arrow(NamedKey::ArrowRight),
            alt | shift,
            true,
            "moveWordRight",
            true,
        ),
        (
            arrow(NamedKey::Backspace),
            cmd,
            true,
            "deleteToLineStart",
            false,
        ),
        (arrow(NamedKey::Delete), cmd, true, "deleteToLineEnd", false),
        (
            arrow(NamedKey::Backspace),
            alt,
            true,
            "deleteWordBackward",
            false,
        ),
        (letter("z"), cmd, true, "undo", false),
        (letter("z"), cmd | shift, true, "redo", false),
        (letter("a"), cmd, true, "selectAll", false),
        (letter("a"), ctrl, true, "moveLineStart", false),
        (letter("e"), ctrl | shift, true, "moveLineEnd", true),
        // Windows and Linux: Ctrl.
        (
            arrow(NamedKey::ArrowLeft),
            ctrl,
            false,
            "moveWordLeft",
            false,
        ),
        (
            arrow(NamedKey::Backspace),
            ctrl,
            false,
            "deleteWordBackward",
            false,
        ),
        (
            arrow(NamedKey::Home),
            ctrl,
            false,
            "moveDocumentStart",
            false,
        ),
        (letter("z"), ctrl, false, "undo", false),
        (letter("z"), ctrl | shift, false, "redo", false),
        (letter("y"), ctrl, false, "redo", false),
        (letter("a"), ctrl, false, "selectAll", false),
    ] {
        let key_name = name(key.clone(), modifiers, mac).unwrap();
        assert_eq!(
            tree.key(key_name),
            vec![command(command_name, extend)],
            "{key:?} {modifiers:?} on {}",
            if mac { "macOS" } else { "Windows and Linux" }
        );
    }
    // What a platform does not bind is nothing: Ctrl+A selects nothing on macOS, Cmd+Left
    // moves no word or line elsewhere.
    assert_ne!(name(letter("a"), ctrl, true), Some("SelectAll"));
    assert_eq!(name(letter("z"), ctrl, true), None);
    assert_eq!(name(letter("y"), cmd, true), None);
    assert_eq!(
        name(arrow(NamedKey::ArrowLeft), cmd, false),
        Some("ArrowLeft")
    );
    assert_eq!(name(letter("a"), cmd, false), None);
    assert_eq!(name(arrow(NamedKey::Tab), ctrl, true), Some("ModTab"));
    assert_eq!(
        name(arrow(NamedKey::Tab), ctrl | shift, false),
        Some("ShiftModTab")
    );
}

#[test]
fn a_text_area_deletes_to_its_lines_ends_as_macos_cmd_backspace_and_delete_do() {
    let root: Node = serde_json::from_value(json!({"id":"root","kind":"window","children":[
        {"id":"area","kind":"textarea","value":"first line\nsecond line","style":{"width":300,"height":80},"children":[]},
        {"id":"field","kind":"input","value":"one two","style":{"width":200},"children":[]}
    ]}))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(400.0, 300.0).unwrap();
    let value = |tree: &Tree, id: &str| tree.entries[id].node.extra().value.clone().unwrap();
    tree.focus("area");
    tree.key("ModHome");
    for _ in 0.."second ".len() + "first line\n".len() {
        tree.key("ArrowRight");
    }
    tree.key("LineBackspace");
    assert_eq!(value(&tree, "area"), "first line\nline");
    tree.key("LineDelete");
    assert_eq!(value(&tree, "area"), "first line\n");
    tree.focus("field");
    tree.key("Home");
    tree.key("ArrowRight");
    tree.key("ArrowRight");
    tree.key("LineDelete");
    assert_eq!(value(&tree, "field"), "on");
    tree.key("LineBackspace");
    assert_eq!(value(&tree, "field"), "");
}

#[test]
fn the_primary_selection_takes_a_text_clients_selection_and_a_middle_press_pastes_into_it() {
    let mut tree = editor(json!({"value":"two\nthree", "valueOffset":10,
        "selection":{"anchor":14, "focus":19}}));
    assert_eq!(tree.take_primary_selection().as_deref(), Some("three"));
    assert_eq!(tree.take_primary_selection(), None, "the same selection");
    tree.focus("after");
    let rect = tree.entries["editor"].rect;
    tree.pointer_move(rect.x0 + 20.0, rect.y0 + 20.0);
    let (target, _) = tree.primary_paste_target();
    assert_eq!(target.as_deref(), Some("editor"), "it took focus");
    assert_eq!(
        tree.paste_primary("editor", "pasted"),
        vec![json!({"type":"textInput", "id":"editor", "text":"pasted"})]
    );
    let mut read_only = editor(json!({"readOnly":true}));
    read_only.focus("after");
    read_only.pointer_move(rect.x0 + 20.0, rect.y0 + 20.0);
    assert_eq!(read_only.primary_paste_target().0, None);
}

#[test]
fn assistive_technology_selects_in_the_documents_offsets_of_a_windowed_value() {
    let mut tree = editor(json!({"value":"ab\ncd", "valueOffset":100, "documentLength":500}));
    assert_eq!(
        tree.accessibility_set_text_selection("editor", 3, 5),
        vec![
            json!({"type":"textCommand", "id":"editor", "command":"setSelection",
            "extend":false, "anchor":103, "focus":105})
        ]
    );
}

/// A key press as the window routes it past the zoom keys (`App::window_event`): to a text
/// client taking raw keys, else the clipboard's shortcuts (the clipboard holds "pasted") and
/// `key_press`.
fn press(
    tree: &mut Tree,
    hotkeys: &Hotkeys,
    key: Key,
    code: KeyCode,
    modifiers: ModifiersState,
    text: Option<&str>,
) -> Vec<Event> {
    let shortcut = ShortcutKey {
        key: key.clone(),
        fallback: None,
    };
    let input = KeyInput {
        logical: &key,
        physical: PhysicalKey::Code(code),
        text,
        repeat: false,
    };
    if let Some(events) = raw_key_down(tree, hotkeys, &shortcut, modifiers, &input) {
        return events;
    }
    let mut board = Board {
        held: Some("pasted".into()),
    };
    let mut events = clipboard_shortcut_action(&key, modifiers)
        .and_then(|action| tree.clipboard_edit(action, &mut board))
        .unwrap_or_default();
    events.extend(key_press(tree, hotkeys, &shortcut, modifiers, false, text));
    events
}

fn release(tree: &mut Tree, key: Key, code: KeyCode, modifiers: ModifiersState) -> Vec<Event> {
    let input = KeyInput {
        logical: &key,
        physical: PhysicalKey::Code(code),
        text: None,
        repeat: false,
    };
    raw_key_up(tree, modifiers, &input)
}

/// The editor's `textKey` event: `key` and `code` going `phase` with `modifiers` held.
fn text_key(
    phase: &str,
    key: &str,
    code: &str,
    modifiers: ModifiersState,
    text: Option<&str>,
) -> Event {
    let mut event = json!({"type":"textKey", "id":"editor", "phase":phase, "key":key,
        "code":code, "repeat":false, "ctrlKey":modifiers.control_key(),
        "altKey":modifiers.alt_key(), "shiftKey":modifiers.shift_key(),
        "metaKey":modifiers.super_key()});
    if let Some(text) = text {
        event["text"] = text.into();
    }
    event.into()
}

fn without_shortcuts(events: Vec<Event>) -> Vec<Event> {
    events
        .into_iter()
        .filter(|event| event.kind() != "shortcut")
        .collect()
}

#[test]
fn a_client_taking_raw_keys_gets_editing_chords_as_keys_and_no_commands() {
    let (ctrl, shift) = (ModifiersState::CONTROL, ModifiersState::SHIFT);
    // macOS selects all and undoes with Cmd, the others with Ctrl.
    let edit = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ctrl
    };
    let letter = |text: &str| Key::Character(text.into());
    let insert = Key::Named(NamedKey::Insert);
    let paste = json!({"type":"textCommand", "id":"editor", "command":"paste", "extend":false,
        "text":"pasted"});
    let chords = [
        (
            letter("c"),
            (KeyCode::KeyC, "KeyC"),
            ctrl,
            "c",
            command("copy", false),
        ),
        (
            letter("x"),
            (KeyCode::KeyX, "KeyX"),
            ctrl,
            "x",
            command("cut", false),
        ),
        (
            letter("v"),
            (KeyCode::KeyV, "KeyV"),
            ctrl,
            "v",
            paste.clone(),
        ),
        (
            insert.clone(),
            (KeyCode::Insert, "Insert"),
            ctrl,
            "Insert",
            command("copy", false),
        ),
        (insert, (KeyCode::Insert, "Insert"), shift, "Insert", paste),
        (
            letter("a"),
            (KeyCode::KeyA, "KeyA"),
            edit,
            "a",
            command("selectAll", false),
        ),
        (
            letter("z"),
            (KeyCode::KeyZ, "KeyZ"),
            edit,
            "z",
            command("undo", false),
        ),
        (
            letter("Z"),
            (KeyCode::KeyZ, "KeyZ"),
            edit | shift,
            "Z",
            command("redo", false),
        ),
        (
            Key::Named(NamedKey::Enter),
            (KeyCode::Enter, "Enter"),
            ctrl,
            "Enter",
            command("submit", false),
        ),
    ];
    let hotkeys = Hotkeys::default();
    for (key, (code, code_name), modifiers, name, expected) in chords {
        let text = matches!(key, Key::Character(_)).then_some(name);
        let mut plain = editor(json!({}));
        let events = press(&mut plain, &hotkeys, key.clone(), code, modifiers, text);
        assert!(
            events.contains(&Event::from(expected)),
            "{name} {modifiers:?} without raw keys: {events:?}"
        );
        assert!(events.iter().all(|event| event.kind() != "textKey"));

        let mut raw = editor(json!({"keys":"raw"}));
        let events = press(&mut raw, &hotkeys, key, code, modifiers, text);
        assert_eq!(
            without_shortcuts(events),
            vec![text_key("down", name, code_name, modifiers, None)],
            "{name} {modifiers:?} with raw keys: no text with Ctrl or Meta held"
        );
    }
}

#[test]
fn escape_alt_letters_and_f10_reach_a_raw_client_instead_of_closing_or_opening_anything() {
    let mut hotkeys = Hotkeys::default();
    // The drawn menu bar's F10 and Alt access key.
    hotkeys.set("F10".into(), true, false, true);
    hotkeys.set("Alt+F".into(), true, false, true);
    let (none, alt) = (ModifiersState::empty(), ModifiersState::ALT);
    let escape = Key::Named(NamedKey::Escape);
    let f10 = Key::Named(NamedKey::F10);
    let f = Key::Character("f".into());
    let kinds = |events: Vec<Event>| {
        events
            .iter()
            .map(|event| event.kind().to_string())
            .collect::<Vec<_>>()
    };

    let mut plain = editor(json!({}));
    assert_eq!(
        kinds(press(
            &mut plain,
            &hotkeys,
            escape.clone(),
            KeyCode::Escape,
            none,
            Some("\u{1b}")
        )),
        ["shortcut", "escape"],
        "Escape closes the modal or overlay"
    );
    assert_eq!(
        kinds(press(
            &mut plain,
            &hotkeys,
            f10.clone(),
            KeyCode::F10,
            none,
            None
        )),
        ["shortcut"],
        "F10 opens the menu bar"
    );
    assert_eq!(
        kinds(press(
            &mut plain,
            &hotkeys,
            f.clone(),
            KeyCode::KeyF,
            alt,
            Some("f")
        )),
        ["shortcut"],
        "Alt+F opens the File menu"
    );

    let mut raw = editor(json!({"keys":"raw"}));
    let shortcut =
        |name: &str| Event::from(json!({"type":"shortcut", "shortcut":name, "rawKeys":true}));
    assert_eq!(
        press(
            &mut raw,
            &hotkeys,
            escape,
            KeyCode::Escape,
            none,
            Some("\u{1b}")
        ),
        vec![
            shortcut("Escape"),
            text_key("down", "Escape", "Escape", none, None)
        ]
    );
    assert_eq!(
        press(&mut raw, &hotkeys, f10, KeyCode::F10, none, None),
        vec![shortcut("F10"), text_key("down", "F10", "F10", none, None)]
    );
    assert_eq!(
        press(&mut raw, &hotkeys, f, KeyCode::KeyF, alt, Some("f")),
        vec![
            shortcut("Alt+F"),
            text_key("down", "f", "KeyF", alt, Some("f"))
        ]
    );
}

#[test]
fn function_and_editing_keys_reach_a_raw_client_with_every_modifier() {
    let (ctrl, alt, shift, none) = (
        ModifiersState::CONTROL,
        ModifiersState::ALT,
        ModifiersState::SHIFT,
        ModifiersState::empty(),
    );
    let named = Key::Named;
    let keys = [
        (named(NamedKey::F1), KeyCode::F1, alt, "F1"),
        (named(NamedKey::F5), KeyCode::F5, ctrl | shift, "F5"),
        (named(NamedKey::F10), KeyCode::F10, shift, "F10"),
        (named(NamedKey::F12), KeyCode::F12, none, "F12"),
        (
            named(NamedKey::Backspace),
            KeyCode::Backspace,
            ctrl,
            "Backspace",
        ),
        (
            named(NamedKey::Backspace),
            KeyCode::Backspace,
            alt,
            "Backspace",
        ),
        (named(NamedKey::Home), KeyCode::Home, ctrl | shift, "Home"),
        (named(NamedKey::End), KeyCode::End, none, "End"),
        (named(NamedKey::PageUp), KeyCode::PageUp, ctrl, "PageUp"),
        (
            named(NamedKey::PageDown),
            KeyCode::PageDown,
            shift | alt,
            "PageDown",
        ),
    ];
    let hotkeys = Hotkeys::default();
    let mut raw = editor(json!({"keys":"raw"}));
    for (key, code, modifiers, name) in keys {
        assert_eq!(
            without_shortcuts(press(&mut raw, &hotkeys, key, code, modifiers, None)),
            vec![text_key("down", name, name, modifiers, None)],
            "{name} {modifiers:?}"
        );
    }

    // Without raw keys they are commands, which keep Shift alone, or nothing of the client's.
    let mut plain = editor(json!({}));
    let mut on_plain =
        |key, code, modifiers| press(&mut plain, &hotkeys, named(key), code, modifiers, None);
    assert_eq!(
        on_plain(NamedKey::Home, KeyCode::Home, ctrl | shift),
        vec![command("moveDocumentStart", true)]
    );
    assert_eq!(
        on_plain(NamedKey::PageUp, KeyCode::PageUp, ctrl),
        vec![
            json!({"type":"shortcut", "shortcut":"Ctrl+PageUp"}),
            command("movePageUp", false)
        ]
    );
    assert_eq!(
        on_plain(NamedKey::PageDown, KeyCode::PageDown, shift | alt),
        vec![
            json!({"type":"shortcut", "shortcut":"Alt+Shift+PageDown"}),
            command("movePageDown", true)
        ]
    );
    assert!(
        on_plain(NamedKey::F10, KeyCode::F10, shift)
            .iter()
            .any(|event| event.kind() == "context"),
        "Shift+F10 asks for the context menu"
    );
}

#[test]
fn a_raw_client_leaves_ctrl_tab_hotkeys_the_menu_key_open_menus_and_the_ime_to_core() {
    let (ctrl, shift, none) = (
        ModifiersState::CONTROL,
        ModifiersState::SHIFT,
        ModifiersState::empty(),
    );
    let tab = Key::Named(NamedKey::Tab);
    let mut hotkeys = Hotkeys::default();
    hotkeys.set("Ctrl+S".into(), true, false, false);
    let mut tree = editor(json!({"keys":"raw"}));
    let no_keys = |events: &[Event]| events.iter().all(|event| event.kind() != "textKey");

    assert_eq!(
        without_shortcuts(press(
            &mut tree,
            &hotkeys,
            tab.clone(),
            KeyCode::Tab,
            none,
            Some("\t")
        )),
        vec![text_key("down", "Tab", "Tab", none, None)]
    );
    assert_eq!(tree.focused.as_deref(), Some("editor"), "Tab is a key");
    let events = press(&mut tree, &hotkeys, tab.clone(), KeyCode::Tab, ctrl, None);
    assert!(no_keys(&events));
    assert_eq!(tree.focused.as_deref(), Some("after"), "Ctrl+Tab left it");
    tree.focus("editor");
    let events = press(&mut tree, &hotkeys, tab, KeyCode::Tab, ctrl | shift, None);
    assert!(no_keys(&events));
    assert_ne!(
        tree.focused.as_deref(),
        Some("editor"),
        "Ctrl+Shift+Tab left it backwards"
    );
    tree.focus("editor");

    assert_eq!(
        press(
            &mut tree,
            &hotkeys,
            Key::Character("s".into()),
            KeyCode::KeyS,
            ctrl,
            Some("s")
        ),
        vec![json!({"type":"shortcut", "shortcut":"Ctrl+S", "rawKeys":true})],
        "the app's hotkey runs instead"
    );
    let events = press(
        &mut tree,
        &hotkeys,
        Key::Named(NamedKey::ContextMenu),
        KeyCode::ContextMenu,
        none,
        None,
    );
    assert!(no_keys(&events));
    assert!(events.iter().any(|event| event.kind() == "context"));

    let menu = crate::menu::expand(&[crate::protocol::TrayMenuItem {
        id: Some("open".into()),
        label: Some("Open".into()),
        ..Default::default()
    }])
    .unwrap();
    let commands = crate::menu::commands(&menu);
    tree.open_popup_menu("r1".into(), menu, commands, Some((20.0, 20.0)))
        .unwrap();
    let down = Key::Named(NamedKey::ArrowDown);
    assert!(no_keys(&press(
        &mut tree,
        &hotkeys,
        down.clone(),
        KeyCode::ArrowDown,
        none,
        None
    )));
    tree.escape();
    assert!(!tree.popup_menu_open());
    assert_eq!(
        without_shortcuts(press(
            &mut tree,
            &hotkeys,
            down.clone(),
            KeyCode::ArrowDown,
            none,
            None
        )),
        vec![text_key("down", "ArrowDown", "ArrowDown", none, None)],
        "the keys are the client's again once the menu closed"
    );

    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "か", None);
    tree.take_interaction_events();
    assert!(
        press(&mut tree, &hotkeys, down, KeyCode::ArrowDown, none, None).is_empty(),
        "the composition's keys are the IME's"
    );
}

#[test]
fn a_raw_client_hears_the_release_of_each_key_whose_press_it_got() {
    let (ctrl, none) = (ModifiersState::CONTROL, ModifiersState::empty());
    let a = Key::Character("a".into());
    let control = Key::Named(NamedKey::Control);
    let s = Key::Character("s".into());
    let mut hotkeys = Hotkeys::default();
    hotkeys.set("Ctrl+S".into(), true, false, false);

    let mut plain = editor(json!({}));
    press(
        &mut plain,
        &hotkeys,
        a.clone(),
        KeyCode::KeyA,
        none,
        Some("a"),
    );
    assert!(release(&mut plain, a.clone(), KeyCode::KeyA, none).is_empty());

    let mut tree = editor(json!({"keys":"raw"}));
    assert_eq!(
        without_shortcuts(press(
            &mut tree,
            &hotkeys,
            a.clone(),
            KeyCode::KeyA,
            none,
            Some("a")
        )),
        vec![text_key("down", "a", "KeyA", none, Some("a"))]
    );
    // A held key repeats its press; it goes up once.
    let repeat = KeyInput {
        logical: &a,
        physical: PhysicalKey::Code(KeyCode::KeyA),
        text: Some("a"),
        repeat: true,
    };
    let shortcut = ShortcutKey {
        key: a.clone(),
        fallback: None,
    };
    press(
        &mut tree,
        &hotkeys,
        a.clone(),
        KeyCode::KeyA,
        none,
        Some("a"),
    );
    assert!(raw_key_down(&mut tree, &hotkeys, &shortcut, none, &repeat).is_some());
    assert_eq!(
        release(&mut tree, a.clone(), KeyCode::KeyA, none),
        vec![text_key("up", "a", "KeyA", none, None)]
    );
    assert!(release(&mut tree, a, KeyCode::KeyA, none).is_empty());
    press(
        &mut tree,
        &hotkeys,
        control.clone(),
        KeyCode::ControlLeft,
        ctrl,
        None,
    );
    press(
        &mut tree,
        &hotkeys,
        s.clone(),
        KeyCode::KeyS,
        ctrl,
        Some("s"),
    );
    assert!(
        release(&mut tree, s, KeyCode::KeyS, ctrl).is_empty(),
        "the hotkey took its press"
    );
    assert_eq!(
        release(&mut tree, control.clone(), KeyCode::ControlLeft, none),
        vec![text_key("up", "Control", "ControlLeft", none, None)]
    );
    let tab = Key::Named(NamedKey::Tab);
    press(
        &mut tree,
        &hotkeys,
        control.clone(),
        KeyCode::ControlLeft,
        ctrl,
        None,
    );
    press(&mut tree, &hotkeys, tab.clone(), KeyCode::Tab, ctrl, None);
    assert_eq!(tree.focused.as_deref(), Some("after"));
    assert_eq!(
        release(&mut tree, control, KeyCode::ControlLeft, none),
        vec![text_key("up", "Control", "ControlLeft", none, None)],
        "focus left it before Ctrl went up: it still hears Ctrl go up"
    );
    tree.focus("editor");
    assert!(
        release(&mut tree, tab, KeyCode::Tab, ctrl).is_empty(),
        "Ctrl+Tab's press left it"
    );
}

#[test]
fn a_key_held_while_focus_moves_to_a_second_raw_client_goes_up_in_both() {
    let raw = |id: &str| {
        json!({"id":id, "kind":"view", "focusTarget":true,
        "textClient":{"keys":"raw"}, "style":{"width":100, "height":40}, "children":[]})
    };
    let document: Node = serde_json::from_value(
        json!({"id":"root", "kind":"window", "children":[raw("editor"), raw("second")]}),
    )
    .unwrap();
    let mut tree = Tree::new(document);
    tree.compute(400.0, 300.0).unwrap();
    let _ = tree.focus("editor");
    let (ctrl, none) = (ModifiersState::CONTROL, ModifiersState::empty());
    let control = Key::Named(NamedKey::Control);
    let hotkeys = Hotkeys::default();
    press(
        &mut tree,
        &hotkeys,
        control.clone(),
        KeyCode::ControlLeft,
        ctrl,
        None,
    );
    let _ = tree.focus("second");
    tree.take_interaction_events();
    let repeat = KeyInput {
        logical: &control,
        physical: PhysicalKey::Code(KeyCode::ControlLeft),
        text: None,
        repeat: true,
    };
    let shortcut = ShortcutKey {
        key: control.clone(),
        fallback: None,
    };
    let control_event = |id: &str, phase: &str, repeat: bool, ctrl_key: bool| {
        Event::from(
            json!({"type":"textKey", "id":id, "phase":phase, "key":"Control",
            "code":"ControlLeft", "repeat":repeat, "ctrlKey":ctrl_key, "altKey":false,
            "shiftKey":false, "metaKey":false}),
        )
    };
    assert_eq!(
        raw_key_down(&mut tree, &hotkeys, &shortcut, ctrl, &repeat),
        Some(vec![control_event("second", "down", true, true)])
    );
    assert_eq!(
        release(&mut tree, control.clone(), KeyCode::ControlLeft, none),
        vec![
            control_event("editor", "up", false, false),
            control_event("second", "up", false, false)
        ],
        "each client that heard Control go down hears it go up"
    );
    assert!(release(&mut tree, control, KeyCode::ControlLeft, none).is_empty());
}

#[test]
fn a_dead_key_is_named_dead_as_in_the_dom() {
    let mut tree = editor(json!({"keys":"raw"}));
    let none = ModifiersState::empty();
    assert_eq!(
        without_shortcuts(press(
            &mut tree,
            &Hotkeys::default(),
            Key::Dead(Some('´')),
            KeyCode::Quote,
            none,
            None
        )),
        vec![text_key("down", "Dead", "Quote", none, None)]
    );
}

#[test]
fn a_client_turned_read_only_while_composing_commits_what_it_shows() {
    let mut tree = editor(json!({}));
    tree.ime_enabled("editor");
    tree.ime_preedit("editor", "か", None);
    tree.take_interaction_events();
    tree.update(document(json!({"readOnly":true})));
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("editor"), "it keeps focus");
    assert_eq!(
        tree.take_interaction_events(),
        vec![
            json!({"type":"composition", "id":"editor", "text":"", "cursor":null}),
            json!({"type":"textInput", "id":"editor", "text":"か"}),
        ]
    );
}
