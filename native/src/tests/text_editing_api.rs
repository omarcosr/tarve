//! The app's editing API on text fields (`tree/text_api.rs`): programmatic replacement that
//! undoes and reports like typing, the selection in UTF-16 offsets, `selectionChange`, and the
//! selection the Linux PRIMARY selection takes and its middle-click paste.
use super::*;
use crate::protocol::{SelectMode, SelectionDirection};

fn fields(nodes: Vec<serde_json::Value>) -> Tree {
    let root: Node =
        serde_json::from_value(json!({"id":"root","kind":"window","children":nodes})).unwrap();
    let mut tree = Tree::new(root);
    tree.compute(400.0, 300.0).unwrap();
    tree
}

fn input(id: &str, value: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut node = json!({"id":id,"kind":"input","value":value,
        "style":{"width":300,"height":30,"fontSize":14,"userSelect":"text"},"children":[]});
    for (key, field) in extra.as_object().unwrap() {
        node[key] = field.clone();
    }
    node
}

fn value<'a>(tree: &'a Tree, id: &str) -> &'a str {
    tree.entries[id].node.extra().value.as_deref().unwrap()
}

fn changes(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter(|event| event.kind() == "change")
        .map(|event| event["value"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_programmatic_replacement_is_one_undo_step_that_reports_like_typing() {
    let mut tree = fields(vec![input("field", "hello world", json!({}))]);
    tree.focus("field");
    tree.type_text("!");
    let events = tree.replace_text("field", "there", Some((6, 11)), SelectMode::Select);
    assert_eq!(
        events,
        vec![json!({"type":"change", "id":"field", "value":"hello there!", "edits":2})]
    );
    assert_eq!(
        tree.text_selection("field"),
        Some((6, 11, SelectionDirection::Forward)),
        "the replacement is selected"
    );
    // Typing right after does not join the replacement's step.
    tree.key("End");
    tree.type_text("?");
    tree.key("Undo");
    assert_eq!(value(&tree, "field"), "hello there!");
    assert_eq!(
        changes(&tree.key("Undo")),
        ["hello world!"],
        "one undo takes the whole replacement back"
    );
    assert_eq!(
        tree.text_selection("field"),
        Some((12, 12, SelectionDirection::None)),
        "the caret it had before the replacement"
    );
    tree.key("Undo");
    assert_eq!(value(&tree, "field"), "hello world");
    tree.key("Redo");
    assert_eq!(changes(&tree.key("Redo")), ["hello there!"]);
}

#[test]
fn a_replacement_without_a_range_takes_the_selection_and_places_the_caret_by_mode() {
    let mut tree = fields(vec![input("field", "abcdef", json!({}))]);
    tree.set_text_selection("field", 1, 3, SelectionDirection::Forward);
    tree.replace_text("field", "XY", None, SelectMode::End);
    assert_eq!(value(&tree, "field"), "aXYdef");
    assert_eq!(
        tree.text_selection("field"),
        Some((3, 3, SelectionDirection::None))
    );
    tree.replace_text("field", "-", None, SelectMode::Start);
    assert_eq!(value(&tree, "field"), "aXY-def");
    assert_eq!(
        tree.text_selection("field"),
        Some((3, 3, SelectionDirection::None))
    );
}

#[test]
fn preserve_moves_the_selection_with_the_text_as_the_dom_does() {
    let mut tree = fields(vec![input("field", "abcdef", json!({}))]);
    // A selection after the range moves by the length the replacement adds.
    tree.set_text_selection("field", 4, 6, SelectionDirection::Backward);
    tree.replace_text("field", "XYZ", Some((1, 2)), SelectMode::Preserve);
    assert_eq!(value(&tree, "field"), "aXYZcdef");
    assert_eq!(
        tree.text_selection("field"),
        Some((6, 8, SelectionDirection::Backward))
    );
    // A caret inside the range: the start goes to the range's start, the end to the
    // replacement's end.
    tree.set_text_selection("field", 2, 2, SelectionDirection::None);
    tree.replace_text("field", "-", Some((1, 4)), SelectMode::Preserve);
    assert_eq!(value(&tree, "field"), "a-cdef");
    assert_eq!(
        tree.text_selection("field"),
        Some((1, 2, SelectionDirection::Forward))
    );
}

#[test]
fn offsets_count_utf16_units_as_javascript_does() {
    // 😀 is two UTF-16 units and four UTF-8 bytes; é one unit and two bytes.
    let mut tree = fields(vec![input("field", "é😀b", json!({}))]);
    tree.set_text_selection("field", 3, 4, SelectionDirection::Forward);
    assert_eq!(tree.selected_text().as_deref(), Some("b"));
    tree.replace_text("field", "c", None, SelectMode::Select);
    assert_eq!(value(&tree, "field"), "é😀c");
    assert_eq!(
        tree.text_selection("field"),
        Some((3, 4, SelectionDirection::Forward))
    );
    // An offset inside the surrogate pair names its character.
    tree.set_text_selection("field", 2, 99, SelectionDirection::Forward);
    assert_eq!(tree.selected_text().as_deref(), Some("😀c"));
}

#[test]
fn setting_a_selection_focuses_the_field_and_clamps_it() {
    let mut tree = fields(vec![
        input("first", "one", json!({})),
        input("second", "two words", json!({})),
    ]);
    tree.focus("first");
    tree.take_interaction_events();
    let events = tree.set_text_selection("second", 4, 99, SelectionDirection::Backward);
    assert_eq!(events, vec![json!({"type":"blur", "id":"first"})]);
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"focus", "id":"second"})]
    );
    assert_eq!(
        tree.text_selection("second"),
        Some((4, 9, SelectionDirection::Backward))
    );
    assert_eq!(tree.text_selection("first"), None, "only focus holds one");
    // A start past the end starts there.
    tree.set_text_selection("second", 7, 2, SelectionDirection::Forward);
    assert_eq!(
        tree.text_selection("second"),
        Some((2, 2, SelectionDirection::None))
    );
    tree.type_text("!");
    assert_eq!(value(&tree, "second"), "tw!o words");
}

#[test]
fn a_replacement_in_a_field_without_focus_leaves_the_focused_selection() {
    let mut tree = fields(vec![
        input("focused", "keep", json!({})),
        input("other", "abc", json!({})),
    ]);
    tree.set_text_selection("focused", 1, 3, SelectionDirection::Forward);
    let events = tree.replace_text("other", "!", None, SelectMode::Preserve);
    assert_eq!(changes(&events), ["abc!"], "its caret is at its end");
    tree.replace_text("other", "Z", Some((0, 1)), SelectMode::Select);
    assert_eq!(value(&tree, "other"), "Zbc!");
    assert_eq!(
        tree.text_selection("focused"),
        Some((1, 3, SelectionDirection::Forward))
    );
}

#[test]
fn a_replacement_is_typed_as_a_paste() {
    let mut tree = fields(vec![
        input("short", "ab", json!({"maxLength": 4})),
        input("locked", "ab", json!({"readOnly": true})),
        input("number", "12", json!({"inputType": "number"})),
        json!({"id":"area","kind":"textarea","value":"","style":{"width":200,"height":80},"children":[]}),
    ]);
    tree.replace_text("short", "cdefg", None, SelectMode::End);
    assert_eq!(value(&tree, "short"), "abcd", "cut to maxLength");
    assert!(
        tree.replace_text("locked", "x", None, SelectMode::End)
            .is_empty()
    );
    assert_eq!(value(&tree, "locked"), "ab");
    assert!(
        tree.replace_text("number", "x", None, SelectMode::End)
            .is_empty()
    );
    assert_eq!(value(&tree, "number"), "12");
    tree.replace_text("area", "a\r\nb\tc\u{7}", None, SelectMode::End);
    assert_eq!(value(&tree, "area"), "a\nb\tc");
}

#[test]
fn a_replacement_that_keeps_the_value_still_selects_by_its_mode() {
    let mut tree = fields(vec![input(
        "field",
        "hello world",
        json!({"reportSelection": true}),
    )]);
    tree.set_text_selection("field", 11, 11, SelectionDirection::None);
    tree.take_interaction_events();
    // The DOM's setRangeText: the same text over 0..5, then the selection the mode names.
    assert!(
        tree.replace_text("field", "hello", Some((0, 5)), SelectMode::Select)
            .is_empty(),
        "no change: the value is the same"
    );
    assert_eq!(
        tree.text_selection("field"),
        Some((0, 5, SelectionDirection::Forward))
    );
    assert_eq!(
        tree.take_interaction_events(),
        vec![
            json!({"type":"selectionChange", "id":"field", "start":0, "end":5, "direction":"forward"})
        ]
    );
    tree.replace_text("field", "world", Some((6, 11)), SelectMode::Start);
    assert_eq!(
        tree.text_selection("field"),
        Some((6, 6, SelectionDirection::None))
    );
    tree.replace_text("field", "world", Some((6, 11)), SelectMode::End);
    assert_eq!(
        tree.text_selection("field"),
        Some((11, 11, SelectionDirection::None))
    );
    // An empty insert changes nothing either.
    tree.replace_text("field", "", Some((3, 3)), SelectMode::Select);
    assert_eq!(
        tree.text_selection("field"),
        Some((3, 3, SelectionDirection::None))
    );
    assert_eq!(value(&tree, "field"), "hello world");
    assert!(
        tree.take_interaction_events()
            .iter()
            .all(|event| event.kind() == "selectionChange")
    );
}

#[test]
fn a_soft_keyboard_delete_removes_exactly_the_units_it_names() {
    let mut tree = fields(vec![input("field", "a👍b", json!({}))]);
    tree.focus("field");
    // Three UTF-16 units: b and the two of 👍; three Backspaces would take the a too.
    assert_eq!(
        changes(&tree.delete_surrounding("field", 3, 0, false)),
        ["a"]
    );
    tree.key("Undo");
    assert_eq!(value(&tree, "field"), "a👍b");
    // A count that ends inside 👍 takes all of it, never half a character.
    tree.set_text_selection("field", 0, 0, SelectionDirection::None);
    assert_eq!(
        changes(&tree.delete_surrounding("field", 0, 2, false)),
        ["b"]
    );

    // In code points: the combining accent alone, where Backspace takes all of é.
    let mut tree = fields(vec![input("accent", "ae\u{301}", json!({}))]);
    tree.focus("accent");
    assert_eq!(
        changes(&tree.delete_surrounding("accent", 1, 0, true)),
        ["ae"]
    );
}

#[test]
fn a_soft_keyboard_delete_keeps_the_selection_and_the_composition() {
    let mut tree = fields(vec![
        input("field", "abcdef", json!({})),
        input("locked", "ab", json!({"readOnly": true})),
    ]);
    tree.set_text_selection("field", 2, 4, SelectionDirection::Forward);
    assert_eq!(
        changes(&tree.delete_surrounding("field", 1, 1, false)),
        ["acdf"]
    );
    assert_eq!(
        tree.text_selection("field"),
        Some((1, 3, SelectionDirection::Forward)),
        "the selected cd is kept"
    );
    // While composing: around the composition, which stays where its text moved.
    tree.set_text_selection("field", 4, 4, SelectionDirection::None);
    tree.ime_preedit("field", "xy", None);
    assert_eq!(
        changes(&tree.delete_surrounding("field", 1, 0, false)),
        ["acd"]
    );
    assert_eq!(tree.ime_display_text().as_deref(), Some("acdxy"));
    assert_eq!(changes(&tree.ime_commit("field", "xy")), ["acdxy"]);

    tree.set_text_selection("locked", 2, 2, SelectionDirection::None);
    assert!(tree.delete_surrounding("locked", 1, 0, false).is_empty());
    assert_eq!(value(&tree, "locked"), "ab");
}

#[test]
fn a_disabled_or_inert_field_takes_no_replacement_and_no_selection() {
    let container = |id: &str, flag: &str, field: serde_json::Value| json!({"id":id,"kind":"column",flag:true,"style":{"width":300},"children":[field]});
    let mut tree = fields(vec![
        input("off", "ab", json!({"disabled": true})),
        container("form", "disabled", input("held", "ab", json!({}))),
        container("aside", "inert", input("hidden", "ab", json!({}))),
    ]);
    for id in ["off", "held", "hidden"] {
        assert!(tree.replace_text(id, "x", None, SelectMode::End).is_empty());
        assert!(
            tree.replace_text(id, "x", Some((0, 2)), SelectMode::Select)
                .is_empty()
        );
        assert_eq!(value(&tree, id), "ab", "{id} keeps its value");
        assert!(
            tree.set_text_selection(id, 0, 1, SelectionDirection::Forward)
                .is_empty()
        );
        assert_eq!(tree.focused, None, "{id} takes no focus");
    }
}

#[test]
fn selection_changes_are_reported_once_per_input_by_fields_that_ask() {
    let mut tree = fields(vec![
        input("watched", "hello", json!({"reportSelection": true})),
        input("quiet", "hello", json!({})),
    ]);
    tree.focus("watched");
    assert_eq!(
        tree.take_interaction_events(),
        vec![
            json!({"type":"focus", "id":"watched"}),
            json!({"type":"selectionChange", "id":"watched", "start":5, "end":5, "direction":"none"}),
        ]
    );
    tree.key("ShiftArrowLeft");
    tree.key("ShiftArrowLeft");
    assert_eq!(
        tree.take_interaction_events(),
        vec![
            json!({"type":"selectionChange", "id":"watched", "start":3, "end":5, "direction":"backward"})
        ],
        "one event for the input, with where it ended up"
    );
    assert!(
        tree.take_interaction_events().is_empty(),
        "nothing moved since"
    );
    tree.type_text("y");
    assert_eq!(
        tree.take_interaction_events(),
        vec![
            json!({"type":"selectionChange", "id":"watched", "start":4, "end":4, "direction":"none"})
        ]
    );
    tree.focus("quiet");
    tree.key("ShiftArrowLeft");
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"focus", "id":"quiet"})],
        "a field without reportSelection reports none"
    );
}

#[test]
fn the_selection_answer_gives_utf16_offsets_of_the_asked_field() {
    let mut tree = fields(vec![
        input("field", "😀ab", json!({})),
        input("other", "", json!({})),
    ]);
    tree.set_text_selection("field", 2, 4, SelectionDirection::Backward);
    assert_eq!(
        tree.selection_answer("r", Some("field")),
        json!({"type":"selection", "requestId":"r", "target":"field", "anchor":6, "focus":4,
            "start":2, "end":4, "direction":"backward"})
    );
    assert_eq!(
        tree.selection_answer("r", Some("other")),
        json!({"type":"selection", "requestId":"r", "target":null, "anchor":0, "focus":0})
    );
}

#[test]
fn the_primary_selection_takes_a_finished_selection_once() {
    let mut tree = fields(vec![
        input("field", "hello world", json!({})),
        input("secret", "hunter2", json!({"inputType": "password"})),
    ]);
    assert_eq!(tree.take_primary_selection(), None, "nothing selected");
    tree.focus("field");
    tree.key("ShiftWordLeft");
    assert_eq!(tree.take_primary_selection().as_deref(), Some("world"));
    assert_eq!(tree.take_primary_selection(), None, "the same selection");
    tree.key("SelectAll");
    assert_eq!(
        tree.take_primary_selection().as_deref(),
        Some("hello world")
    );
    tree.key("ArrowLeft");
    assert_eq!(
        tree.take_primary_selection(),
        None,
        "a caret leaves PRIMARY as it was"
    );
    tree.focus("secret");
    tree.key("SelectAll");
    assert_eq!(tree.take_primary_selection(), None, "never a password");
}

#[test]
fn the_primary_selection_waits_for_a_drag_to_end() {
    let mut tree = fields(vec![input("field", "hello world", json!({}))]);
    let rect = tree.entries["field"].rect;
    let y = (rect.y0 + rect.y1) / 2.0;
    tree.pointer_move(rect.x0 + 14.0, y);
    tree.pointer_down();
    tree.pointer_move(rect.x1 - 4.0, y);
    assert_eq!(tree.take_primary_selection(), None, "still dragging");
    tree.pointer_up();
    let selected = tree.selected_text().expect("the drag selected text");
    assert_eq!(tree.take_primary_selection(), Some(selected));
}

#[test]
fn a_middle_press_pastes_the_primary_selection_at_the_pointer() {
    let mut tree = fields(vec![
        input("source", "copy me", json!({})),
        input("target", "ab", json!({})),
        input("locked", "ab", json!({"readOnly": true})),
    ]);
    tree.focus("source");
    tree.key("SelectAll");
    let primary = tree.take_primary_selection().unwrap();
    // Before the "b" of the target.
    let rect = tree.entries["target"].rect;
    let left = f64::from(
        tree.entries["target"]
            .node
            .insets(crate::protocol::StyleKey::Padding)[3],
    );
    tree.pointer_move(rect.x0 + left + 9.0, (rect.y0 + rect.y1) / 2.0);
    let (target, events) = tree.primary_paste_target();
    assert_eq!(target.as_deref(), Some("target"));
    assert_eq!(events, vec![json!({"type":"blur", "id":"source"})]);
    let (caret, _, _) = tree.text_selection("target").unwrap();
    assert_ne!(caret, 2, "at the pointer, not the end");
    let events = tree.paste_primary("target", &primary);
    assert_eq!(
        changes(&events),
        [format!("{}{primary}{}", &"ab"[..caret], &"ab"[caret..])]
    );
    // Over a read-only field nothing takes focus or pastes.
    let rect = tree.entries["locked"].rect;
    tree.pointer_move(rect.x0 + 20.0, (rect.y0 + rect.y1) / 2.0);
    assert_eq!(tree.primary_paste_target(), (None, vec![]));
    assert!(
        tree.paste_primary("locked", "x").is_empty(),
        "a field without focus takes no paste"
    );
}

#[test]
fn a_middle_press_on_a_field_that_reports_pastes_hands_the_app_the_primary_selection() {
    let mut tree = fields(vec![input("target", "ab", json!({"reportPaste": true}))]);
    let rect = tree.entries["target"].rect;
    tree.pointer_move(rect.x0 + 20.0, (rect.y0 + rect.y1) / 2.0);
    let (target, _) = tree.primary_paste_target();
    assert_eq!(target.as_deref(), Some("target"));
    assert_eq!(
        tree.paste_primary("target", "one\ttwo"),
        vec![json!({"type":"paste", "id":"target", "text":"one\ttwo"})]
    );
    assert_eq!(value(&tree, "target"), "ab", "the field takes none of it");
}
