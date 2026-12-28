use super::*;
use crate::protocol::pointer_handlers::CONTEXT_MENU;
use crate::tree::{EditAction, TextClipboard};
use serde_json::Value;

#[derive(Default)]
struct Clipboard(Option<String>);

impl TextClipboard for Clipboard {
    fn text(&mut self) -> Option<String> {
        self.0.clone()
    }
    fn set_text(&mut self, text: String) -> bool {
        self.0 = Some(text);
        true
    }
}

/// A 640×480 window holding a `kind` field ("field") with `value`, selectable text ("words") and
/// a pressable ("pad") below it; `field` adjusts the field first.
fn page(kind: &str, value: &str, field: impl FnOnce(&mut Node)) -> Tree {
    let mut input = node(
        "field",
        kind,
        json!({"width":240,"height":40,"fontSize":14,"userSelect":"text"}),
        vec![],
    );
    input.extra_mut().value = Some(value.into());
    field(&mut input);
    let words: Node = serde_json::from_value(json!({
        "id":"words", "kind":"text", "text":"Selectable words",
        "style":{"fontSize":14,"userSelect":"text","width":300}, "children":[]
    }))
    .unwrap();
    let pad = node("pad", "pressable", json!({"width":100,"height":40}), vec![]);
    let mut tree = Tree::new(root(vec![input, words, pad]));
    tree.compute(640.0, 480.0).unwrap();
    tree
}

fn secondary_click(tree: &mut Tree, x: f64, y: f64) -> Vec<Event> {
    tree.pointer_move(x, y);
    let mut events = tree.pointer_button(2, true);
    events.extend(tree.pointer_context());
    events.extend(tree.pointer_button(2, false));
    events
}

/// The open menu's items that can run, by name.
fn enabled(tree: &mut Tree) -> Vec<String> {
    let menu = tree.edit_menu_snapshot_json();
    menu["items"]
        .as_array()
        .expect("a menu is open")
        .iter()
        .filter(|item| item["enabled"] == true)
        .map(|item| item["action"].as_str().unwrap().to_string())
        .collect()
}

/// Chooses `action` in the open menu and runs it as a host does apart from the clipboard.
fn choose(tree: &mut Tree, action: EditAction) -> Vec<Event> {
    assert!(tree.choose_edit_menu_item(action), "{action:?} can run");
    assert!(!tree.edit_menu_open(), "choosing closes the menu");
    let chosen = tree
        .take_edit_action()
        .expect("the choice waits for the host");
    tree.edit_action(chosen)
}

fn value(tree: &Tree) -> &str {
    tree.entries["field"].node.extra().value.as_deref().unwrap()
}

#[test]
fn a_secondary_click_on_a_field_focuses_it_and_opens_the_menu_at_the_pointer() {
    let mut tree = page("input", "hello world", |_| {});
    let events = secondary_click(&mut tree, 200.0, 20.0);
    assert_eq!(
        events,
        vec![json!({"type":"context", "id":"field", "x":200.0, "y":20.0})]
    );
    assert_eq!(tree.focused.as_deref(), Some("field"));
    let menu = tree.edit_menu_snapshot_json();
    assert_eq!(
        (menu["x"].as_f64(), menu["y"].as_f64()),
        (Some(200.0), Some(20.0))
    );
    assert_eq!(menu["target"], "field");
    let actions: Vec<&str> = menu["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["action"].as_str().unwrap())
        .collect();
    assert_eq!(
        actions,
        [
            "undo",
            "redo",
            "cut",
            "copy",
            "paste",
            "delete",
            "selectAll"
        ]
    );
    // No history, no selection, nothing on the clipboard: only Select All runs.
    assert_eq!(enabled(&mut tree), ["selectAll"]);

    tree.escape();
    tree.set_clipboard_probe(|| true);
    secondary_click(&mut tree, 200.0, 20.0);
    assert_eq!(enabled(&mut tree), ["paste", "selectAll"]);
}

#[test]
fn a_secondary_click_inside_the_selection_keeps_it_and_outside_moves_the_caret() {
    let mut tree = page("input", "hello world", |_| {});
    let _ = tree.focus("field");
    tree.key("Home");
    tree.key("ShiftWordRight");
    assert_eq!(tree.selected_text().as_deref(), Some("hello"));
    secondary_click(&mut tree, 4.0, 20.0);
    assert_eq!(tree.selected_text().as_deref(), Some("hello"));
    assert_eq!(enabled(&mut tree), ["cut", "copy", "delete", "selectAll"]);
    // Escape closes the menu and is no app `escape`.
    assert!(tree.escape().is_empty());
    assert!(!tree.edit_menu_open());

    secondary_click(&mut tree, 230.0, 20.0);
    assert_eq!(tree.selected_text(), None);
    assert_eq!(tree.caret_for_test(), "hello world".len());
    assert_eq!(enabled(&mut tree), ["selectAll"]);
}

#[test]
fn each_item_does_what_its_shortcut_does() {
    // One tree runs each step from the menu, its twin from the shortcut's key.
    let mut menu = page("textarea", "", |_| {});
    let mut keys = page("textarea", "", |_| {});
    for tree in [&mut menu, &mut keys] {
        let _ = tree.focus("field");
        tree.type_text("one");
        tree.type_text(" two");
    }
    for (action, key) in [
        (EditAction::Undo, "Undo"),
        (EditAction::Redo, "Redo"),
        (EditAction::SelectAll, "SelectAll"),
        (EditAction::Delete, "Delete"),
        (EditAction::Undo, "Undo"),
    ] {
        menu.key("ContextMenu");
        let from_menu = choose(&mut menu, action);
        let from_key = keys.key(key);
        assert_eq!(from_menu, from_key, "{action:?}");
        assert_eq!(value(&menu), value(&keys), "{action:?}");
        assert_eq!(menu.selected_text(), keys.selected_text(), "{action:?}");
    }
    assert_eq!(value(&menu), "one two");
    // The undo after Delete restored the selection it deleted.
    assert_eq!(menu.selected_text().as_deref(), Some("one two"));
}

#[test]
fn cut_copy_and_paste_go_through_the_clipboard_as_their_shortcuts_do() {
    let mut tree = page("input", "hello world", |_| {});
    tree.set_clipboard_probe(|| true);
    let mut clipboard = Clipboard::default();
    let _ = tree.focus("field");
    tree.key("Home");
    tree.key("ShiftWordRight");

    tree.key("ContextMenu");
    assert!(tree.choose_edit_menu_item(EditAction::Copy));
    let copy = tree.take_edit_action().unwrap();
    assert_eq!(tree.clipboard_edit(copy, &mut clipboard), Some(vec![]));
    assert_eq!(clipboard.0.as_deref(), Some("hello"));
    assert_eq!(value(&tree), "hello world");

    tree.key("ContextMenu");
    assert!(tree.choose_edit_menu_item(EditAction::Cut));
    let cut = tree.take_edit_action().unwrap();
    assert_eq!(
        tree.clipboard_edit(cut, &mut clipboard),
        Some(vec![
            json_event!({"type":"change", "id":"field", "value":" world", "edits":1})
        ])
    );

    clipboard.0 = Some("bye".into());
    tree.key("ContextMenu");
    assert!(tree.choose_edit_menu_item(EditAction::Paste));
    let paste = tree.take_edit_action().unwrap();
    assert_eq!(
        tree.clipboard_edit(paste, &mut clipboard),
        Some(vec![
            json_event!({"type":"change", "id":"field", "value":"bye world", "edits":2})
        ])
    );
    // Paste and Cut are undo steps of their own.
    tree.key("Undo");
    assert_eq!(value(&tree), " world");
    tree.key("Undo");
    assert_eq!(value(&tree), "hello world");
    // A clipboard without text leaves Paste to the host (files, images).
    clipboard.0 = None;
    assert_eq!(tree.clipboard_edit(EditAction::Paste, &mut clipboard), None);
}

#[test]
fn a_field_that_reports_pastes_takes_none_of_one_and_the_app_gets_the_text_as_it_is() {
    let reporting = |field: &mut Node| field.extra_mut().text_hints.report_paste = true;
    let mut clipboard = Clipboard(Some("one\ttwo\r\nthree".into()));
    let mut tree = page("input", "ab", reporting);
    let _ = tree.focus("field");
    assert_eq!(
        tree.clipboard_edit(EditAction::Paste, &mut clipboard),
        Some(vec![
            json_event!({"type":"paste", "id":"field", "text":"one\ttwo\r\nthree"})
        ])
    );
    assert_eq!(value(&tree), "ab");

    // Without it, a one-line field leaves the line breaks and tabs out.
    let mut plain = page("input", "", |_| {});
    let _ = plain.focus("field");
    plain.clipboard_edit(EditAction::Paste, &mut clipboard);
    assert_eq!(value(&plain), "onetwothree");

    // A field the user cannot edit reports no paste.
    let mut locked = page("input", "ab", |field| {
        reporting(field);
        field.read_only = true;
    });
    let _ = locked.focus("field");
    let events = locked
        .clipboard_edit(EditAction::Paste, &mut clipboard)
        .unwrap();
    assert!(events.iter().all(|event| event["type"] != "paste"));
    assert_eq!(value(&locked), "ab");
}

#[test]
fn a_reported_paste_drops_an_open_composition_as_a_typed_in_paste_does() {
    let mut clipboard = Clipboard(Some("pasted".into()));
    let mut tree = page("input", "ab", |field| {
        field.extra_mut().text_hints.report_paste = true;
    });
    let _ = tree.focus("field");
    tree.ime_enabled("field");
    tree.ime_preedit("field", "日", None);
    assert_eq!(
        tree.clipboard_edit(EditAction::Paste, &mut clipboard),
        Some(vec![
            json_event!({"type":"paste", "id":"field", "text":"pasted"})
        ])
    );
    // What the IME still sends for that composition is not typed.
    assert!(tree.ime_commit("field", "日").is_empty());
    assert_eq!(value(&tree), "ab");
}

#[test]
fn read_only_and_password_fields_enable_what_their_shortcuts_would_do() {
    let mut read_only = page("input", "secret", |field| field.read_only = true);
    read_only.set_clipboard_probe(|| true);
    let _ = read_only.focus("field");
    read_only.type_text("x");
    read_only.key("SelectAll");
    read_only.key("ContextMenu");
    assert_eq!(enabled(&mut read_only), ["copy", "selectAll"]);

    let mut password = page("input", "secret", |field| {
        field.input_type = protocol::InputType::Password;
    });
    password.set_clipboard_probe(|| true);
    let _ = password.focus("field");
    password.key("SelectAll");
    password.key("ContextMenu");
    assert_eq!(enabled(&mut password), ["paste", "delete", "selectAll"]);
}

#[test]
fn on_context_menu_holds_the_menu_until_the_app_answers() {
    let mut tree = page("input", "hello", |field| {
        field.pointer_handlers = CONTEXT_MENU
    });
    let events = secondary_click(&mut tree, 200.0, 20.0);
    assert_eq!(
        events,
        vec![json!({"type":"context", "id":"field", "x":200.0, "y":20.0, "seq":1})]
    );
    assert!(!tree.edit_menu_open());
    tree.answer_context(1, true);
    assert!(!tree.edit_menu_open(), "preventDefault keeps it shut");

    let events = secondary_click(&mut tree, 200.0, 20.0);
    assert_eq!(events[0]["seq"], 2);
    tree.answer_context(1, false);
    assert!(
        !tree.edit_menu_open(),
        "an answer to an older request opens nothing"
    );
    tree.answer_context(2, false);
    assert!(tree.edit_menu_open());
}

#[test]
fn the_menu_key_opens_the_menu_under_the_caret_and_reaches_any_focused_node() {
    let mut tree = page("input", "hello", |_| {});
    let _ = tree.focus("field");
    tree.type_text("!");
    let events = tree.key("ContextMenu");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["type"], "context");
    assert_eq!(events[0]["id"], "field");
    let caret = tree.ime_cursor_area().unwrap();
    assert_eq!(
        (events[0]["x"].as_f64(), events[0]["y"].as_f64()),
        (Some(caret.x0), Some(caret.y1))
    );
    let menu = tree.edit_menu_snapshot_json();
    assert_eq!(
        (menu["x"].clone(), menu["y"].clone()),
        (events[0]["x"].clone(), events[0]["y"].clone())
    );
    // From the keyboard the first item that can run is picked; the arrows skip the others.
    assert_eq!(menu["items"][0]["highlighted"], true);
    tree.key("ArrowDown");
    assert_eq!(
        tree.edit_menu_snapshot_json()["items"][6]["highlighted"],
        true
    );
    tree.key("ArrowDown");
    assert_eq!(
        tree.edit_menu_snapshot_json()["items"][0]["highlighted"],
        true
    );
    tree.key("ArrowUp");
    tree.key("Enter");
    assert_eq!(tree.take_edit_action(), Some(EditAction::SelectAll));
    assert!(!tree.edit_menu_open());

    // A focused node that is no text field gets the event at its centre, and no menu.
    let mut pad = page("input", "", |_| {});
    let _ = pad.focus("pad");
    let rect = pad.entries["pad"].rect;
    assert_eq!(
        pad.key("ContextMenu"),
        vec![json!({"type":"context", "id":"pad", "x":rect.center().x, "y":rect.center().y})]
    );
    assert_eq!(pad.edit_menu_snapshot_json(), Value::Null);
}

#[test]
fn selectable_text_gets_copy_and_select_all() {
    let mut tree = page("input", "", |_| {});
    let _ = tree.focus("field");
    let words = tree.entries["words"].rect;
    let at = (words.x0 + 2.0, words.center().y);
    let events = secondary_click(&mut tree, at.0, at.1);
    // The field lets go: Select All and Copy are the page selection's.
    assert_eq!(events, vec![json!({"type":"blur", "id":"field"})]);
    assert_eq!(tree.edit_menu_snapshot_json()["target"], "words");
    assert_eq!(enabled(&mut tree), ["selectAll"]);
    assert!(choose(&mut tree, EditAction::SelectAll).is_empty());
    assert_eq!(tree.selected_text().as_deref(), Some("Selectable words"));

    secondary_click(&mut tree, at.0, at.1);
    assert_eq!(enabled(&mut tree), ["copy", "selectAll"]);
    assert!(tree.choose_edit_menu_item(EditAction::Copy));
    let mut clipboard = Clipboard::default();
    let copy = tree.take_edit_action().unwrap();
    tree.clipboard_edit(copy, &mut clipboard);
    assert_eq!(clipboard.0.as_deref(), Some("Selectable words"));

    // The Menu key opens it on the page's selection too, after the text's `context` event.
    let events = tree.key("ContextMenu");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["type"], "context");
    assert_eq!(events[0]["id"], "words");
    assert_eq!(enabled(&mut tree), ["copy", "selectAll"]);
}

#[test]
fn on_context_menu_of_selected_text_can_keep_the_menu_keys_menu_shut() {
    let mut words: Node = serde_json::from_value(json!({
        "id":"words", "kind":"text", "text":"Selectable words",
        "style":{"fontSize":14,"userSelect":"text","width":300}, "children":[]
    }))
    .unwrap();
    words.pointer_handlers = CONTEXT_MENU;
    let mut tree = Tree::new(root(vec![words]));
    tree.compute(640.0, 480.0).unwrap();
    let words = tree.entries["words"].rect;
    secondary_click(&mut tree, words.x0 + 2.0, words.center().y);
    choose(&mut tree, EditAction::SelectAll);

    let events = tree.key("ContextMenu");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], "words");
    let seq = events[0]["seq"]
        .as_u64()
        .expect("the menu waits for the app");
    assert!(!tree.edit_menu_open());
    tree.answer_context(seq, true);
    assert!(!tree.edit_menu_open(), "preventDefault keeps it shut");
    let events = tree.key("ContextMenu");
    tree.answer_context(events[0]["seq"].as_u64().unwrap(), false);
    assert_eq!(enabled(&mut tree), ["copy", "selectAll"]);
}

/// A 640×480 window holding pressable "outer", with `onContextMenu`, around a view around
/// pressable "inner" at the top left, with `onContextMenu` too when `inner_handles`.
fn nested_pressables(inner_handles: bool) -> Tree {
    let mut inner = node(
        "inner",
        "pressable",
        json!({"width":60,"height":30}),
        vec![],
    );
    if inner_handles {
        inner.pointer_handlers = CONTEXT_MENU;
    }
    let slot = node(
        "slot",
        "view",
        json!({"width":100,"height":50}),
        vec![inner],
    );
    let mut outer = node(
        "outer",
        "pressable",
        json!({"width":200,"height":80}),
        vec![slot],
    );
    outer.pointer_handlers = CONTEXT_MENU;
    let mut tree = Tree::new(root(vec![outer]));
    tree.compute(640.0, 480.0).unwrap();
    tree
}

#[test]
fn a_secondary_press_reaches_the_nearest_node_holding_it_with_on_context_menu() {
    let mut tree = nested_pressables(false);
    assert_eq!(
        secondary_click(&mut tree, 20.0, 15.0),
        vec![json!({"type":"context", "id":"outer", "x":20.0, "y":15.0})]
    );
    assert_eq!(tree.edit_menu_snapshot_json(), Value::Null);

    // A node's own handler wins over the ones around it.
    let mut own = nested_pressables(true);
    assert_eq!(
        secondary_click(&mut own, 20.0, 15.0),
        vec![json!({"type":"context", "id":"inner", "x":20.0, "y":15.0})]
    );
}

#[test]
fn a_secondary_press_on_a_label_or_the_padding_of_a_view_with_on_context_menu_reaches_it() {
    let label: Node = serde_json::from_value(json!({
        "id":"label", "kind":"text", "text":"Clock",
        "style":{"fontSize":14,"width":100,"height":20}, "children":[]
    }))
    .unwrap();
    let button = node(
        "button",
        "pressable",
        json!({"width":100,"height":30}),
        vec![],
    );
    let mut slot = node(
        "slot",
        "view",
        json!({"width":200,"height":100,"padding":10}),
        vec![label, button],
    );
    slot.pointer_handlers = CONTEXT_MENU;
    let mut tree = Tree::new(root(vec![slot]));
    tree.compute(640.0, 480.0).unwrap();
    let slot = tree.entries["slot"].rect;
    let points = [
        tree.entries["label"].rect.center(),
        (slot.x0 + 5.0, slot.y0 + 5.0).into(),
        tree.entries["button"].rect.center(),
    ];
    for at in points {
        assert_eq!(
            secondary_click(&mut tree, at.x, at.y),
            vec![json!({"type":"context", "id":"slot", "x":at.x, "y":at.y})],
            "at {at:?}"
        );
    }
}

#[test]
fn the_menu_key_reaches_the_nearest_node_holding_the_focused_one_with_on_context_menu() {
    for (inner_handles, target) in [(false, "outer"), (true, "inner")] {
        let mut tree = nested_pressables(inner_handles);
        let _ = tree.focus("inner");
        // At the focused node's centre, whichever node gets it.
        let centre = tree.entries["inner"].rect.center();
        assert_eq!(
            tree.key("ContextMenu"),
            vec![json!({"type":"context", "id":target, "x":centre.x, "y":centre.y})]
        );
    }
}

#[test]
fn assistive_technologys_context_menu_action_reaches_the_nearest_node_with_on_context_menu() {
    for (inner_handles, target) in [(false, "outer"), (true, "inner")] {
        let tree = nested_pressables(inner_handles);
        let centre = tree.entries["inner"].rect.center();
        assert_eq!(
            tree.accessibility_context("inner"),
            vec![json!({"type":"context", "id":target, "x":centre.x, "y":centre.y})]
        );
    }
}

#[test]
fn a_secondary_press_in_a_portal_layer_does_not_reach_the_nodes_holding_the_layer() {
    let item = node(
        "item",
        "pressable",
        json!({"width":200,"height":40}),
        vec![],
    );
    let mut layer = node(
        "layer",
        "view",
        json!({"position":"absolute","top":40,"left":0,"width":200,"height":40}),
        vec![item],
    );
    layer.portal = true;
    let mut trigger = node(
        "trigger",
        "pressable",
        json!({"width":200,"height":30}),
        vec![layer],
    );
    trigger.pointer_handlers = CONTEXT_MENU;
    let mut tree = Tree::new(root(vec![trigger]));
    tree.compute(640.0, 480.0).unwrap();
    assert_eq!(
        secondary_click(&mut tree, 20.0, 55.0),
        vec![json!({"type":"context", "id":"item", "x":20.0, "y":55.0})]
    );
}

#[test]
fn a_context_menu_in_a_modal_does_not_reach_the_nodes_holding_the_modal() {
    let button = node(
        "button",
        "pressable",
        json!({"width":100,"height":30}),
        vec![],
    );
    let mut dialog = node(
        "dialog",
        "view",
        json!({"width":200,"height":60}),
        vec![button],
    );
    dialog.modal = true;
    let mut card = node(
        "card",
        "view",
        json!({"width":300,"height":100}),
        vec![dialog],
    );
    card.pointer_handlers = CONTEXT_MENU;
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(640.0, 480.0).unwrap();
    assert_eq!(
        secondary_click(&mut tree, 20.0, 15.0),
        vec![json!({"type":"context", "id":"button", "x":20.0, "y":15.0})]
    );
    let _ = tree.focus("button");
    assert_eq!(tree.key("ContextMenu")[0]["id"], "button");
    assert_eq!(tree.accessibility_context("button")[0]["id"], "button");
}

#[test]
fn a_field_keeps_its_event_and_menu_inside_a_node_with_on_context_menu() {
    let mut input = node(
        "field",
        "input",
        json!({"width":240,"height":40,"fontSize":14,"userSelect":"text"}),
        vec![],
    );
    input.extra_mut().value = Some("hello".into());
    let mut card = node(
        "card",
        "pressable",
        json!({"width":300,"height":100}),
        vec![input],
    );
    card.pointer_handlers = CONTEXT_MENU;
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(640.0, 480.0).unwrap();
    assert_eq!(
        secondary_click(&mut tree, 200.0, 20.0),
        vec![json!({"type":"context", "id":"field", "x":200.0, "y":20.0})]
    );
    assert_eq!(tree.edit_menu_snapshot_json()["target"], "field");

    tree.escape();
    let events = tree.key("ContextMenu");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], "field");
    assert!(events[0]["seq"].is_null(), "the card cannot hold its menu");
    assert_eq!(tree.edit_menu_snapshot_json()["target"], "field");
    assert_eq!(tree.accessibility_context("field")[0]["id"], "field");
}

#[test]
fn a_diffs_select_all_is_disabled_as_ctrl_a_selects_nothing_there() {
    let mut diff = node(
        "diff",
        "diff",
        json!({"width":460,"userSelect":"text"}),
        vec![],
    );
    diff.extra_mut().source =
        "--- a/demo.rs\n+++ b/demo.rs\n@@ -1 +1 @@\n-old value\n+new value\n".into();
    let mut tree = Tree::new(root(vec![diff]));
    tree.compute(500.0, 160.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["diff"].rect;
    secondary_click(&mut tree, rect.x0 + 40.0, rect.y0 + 13.0 * 1.5 * 1.5);
    assert_eq!(tree.edit_menu_snapshot_json()["target"], "diff");
    assert!(enabled(&mut tree).is_empty());
    tree.escape();
    tree.key("SelectAll");
    assert_eq!(
        tree.selected_text(),
        None,
        "Ctrl+A selects nothing in a diff"
    );
}

#[test]
fn the_open_menu_takes_the_pointer_and_keys() {
    let mut tree = page("input", "hello", |_| {});
    let _ = tree.focus("field");
    tree.key("SelectAll");
    secondary_click(&mut tree, 20.0, 20.0);
    // Typing and the wheel do not reach the page under the menu.
    assert!(tree.type_text("x").is_empty());
    assert_eq!(value(&tree), "hello");
    let turn = crate::tree::WheelTurn::new(crate::tree::WheelKind::Plain, (0.0, 40.0), None);
    assert_eq!(tree.wheel_turn(turn, true), (vec![], vec![]));
    // Hovering an item lights it; a click on it chooses it.
    let copy = tree.edit_menu_snapshot_json()["items"][3].clone();
    let (x, y) = (
        copy["x"].as_f64().unwrap() + 20.0,
        copy["y"].as_f64().unwrap() + copy["height"].as_f64().unwrap() / 2.0,
    );
    assert!(tree.pointer_move(x, y).is_empty());
    assert_eq!(
        tree.edit_menu_snapshot_json()["items"][3]["highlighted"],
        true
    );
    assert!(tree.pointer_down().is_empty());
    assert!(tree.pointer_up().is_empty());
    assert_eq!(tree.take_edit_action(), Some(EditAction::Copy));

    // A press outside closes it and is not the page's: the pressable under it gets no click.
    secondary_click(&mut tree, 200.0, 20.0);
    let pad = tree.entries["pad"].rect;
    tree.pointer_move(pad.center().x, pad.center().y);
    assert!(tree.pointer_down().is_empty());
    assert!(!tree.edit_menu_open());
    assert!(tree.pointer_up().is_empty());
    assert_eq!(tree.take_edit_action(), None);
    // The next press is the page's again.
    tree.pointer_down();
    assert_eq!(tree.pointer_up()[0]["type"], "click");
}

#[test]
fn the_open_menu_takes_the_clipboard_shortcuts_and_app_hotkeys() {
    use crate::runtime::{app_shortcut, shortcut_key};
    use winit::keyboard::{Key, KeyCode, ModifiersState, PhysicalKey};
    let ctrl = |tree: &Tree, letter: &str, code: KeyCode| {
        let key = Key::Character(letter.into());
        let key = shortcut_key(&key, &key, PhysicalKey::Code(code), false, false, || {
            Some(true)
        });
        app_shortcut(tree, &key, ModifiersState::CONTROL)
    };
    let mut tree = page("input", "hello", |_| {});
    let mut clipboard = Clipboard(Some("bye".into()));
    assert!(ctrl(&tree, "s", KeyCode::KeyS).is_some());
    let _ = tree.focus("field");
    tree.key("SelectAll");
    tree.key("ContextMenu");

    assert_eq!(ctrl(&tree, "s", KeyCode::KeyS), None);
    assert_eq!(
        tree.clipboard_edit(EditAction::Paste, &mut clipboard),
        Some(vec![])
    );
    assert_eq!(
        tree.clipboard_edit(EditAction::Cut, &mut clipboard),
        Some(vec![])
    );
    assert_eq!(value(&tree), "hello");
    assert_eq!(clipboard.0.as_deref(), Some("bye"));
    assert!(tree.edit_menu_open(), "the menu stays as it was");
}

#[test]
fn a_disabled_or_inert_container_has_no_menu_for_what_it_holds_portaled_or_not() {
    let document = |disabled: bool, inert: bool, portal: bool| {
        let mut field = node(
            "field",
            "input",
            json!({"width":240,"height":40,"fontSize":14,"shrink":0}),
            vec![],
        );
        field.extra_mut().value = Some("hello".into());
        let words: Node = serde_json::from_value(json!({
            "id":"words", "kind":"text", "text":"Selectable words",
            "style":{"fontSize":14,"userSelect":"text","width":300}, "children":[]
        }))
        .unwrap();
        let mut layer = node("layer", "column", json!({"width":300}), vec![field, words]);
        layer.portal = portal;
        let mut holder = node("holder", "column", json!({"width":300}), vec![layer]);
        holder.disabled = disabled;
        holder.inert = inert;
        root(vec![holder])
    };
    for portal in [false, true] {
        for (disabled, inert) in [(true, false), (false, true)] {
            let case = format!("portal {portal} disabled {disabled} inert {inert}");
            let mut tree = Tree::new(document(disabled, inert, portal));
            tree.compute(640.0, 480.0).unwrap();
            let field = tree.entries["field"].rect;
            let words = tree.entries["words"].rect;
            secondary_click(&mut tree, field.center().x, field.center().y);
            assert!(!tree.edit_menu_open(), "the field's, {case}");
            secondary_click(&mut tree, words.x0 + 2.0, words.center().y);
            assert!(!tree.edit_menu_open(), "the text's, {case}");

            // Open on what takes input, a menu closes once its holder stops taking it.
            tree.update(document(false, false, portal));
            tree.compute(640.0, 480.0).unwrap();
            secondary_click(&mut tree, field.center().x, field.center().y);
            assert!(tree.edit_menu_open(), "{case}");
            tree.update(document(disabled, inert, portal));
            assert!(!tree.edit_menu_open(), "the field's closes, {case}");

            tree.update(document(false, false, portal));
            tree.compute(640.0, 480.0).unwrap();
            secondary_click(&mut tree, words.x0 + 2.0, words.center().y);
            assert!(tree.edit_menu_open(), "{case}");
            tree.update(document(disabled, inert, portal));
            assert!(!tree.edit_menu_open(), "the text's closes, {case}");
            // Nor does the Menu key reach the text the page's selection was in.
            assert!(tree.key("ContextMenu").is_empty(), "{case}");
            assert!(!tree.edit_menu_open(), "{case}");
        }
    }
}

#[test]
fn a_modal_over_the_page_closes_its_menus_and_opens_none_until_it_goes() {
    let document = |open: bool| {
        let mut field = node(
            "field",
            "input",
            json!({"width":240,"height":40,"fontSize":14,"shrink":0}),
            vec![],
        );
        field.extra_mut().value = Some("hello".into());
        let words: Node = serde_json::from_value(json!({
            "id":"words", "kind":"text", "text":"Selectable words",
            "style":{"fontSize":14,"userSelect":"text","width":300}, "children":[]
        }))
        .unwrap();
        let mut children = vec![field, words];
        if open {
            let mut dialog = node(
                "dialog",
                "column",
                json!({"position":"absolute","left":400,"top":300,"width":100,"height":100}),
                vec![],
            );
            dialog.modal = true;
            children.push(dialog);
        }
        root(children)
    };
    let mut tree = Tree::new(document(false));
    tree.compute(640.0, 480.0).unwrap();
    let field = tree.entries["field"].rect;
    let words = tree.entries["words"].rect;
    let text_at = (words.x0 + 2.0, words.center().y);

    secondary_click(&mut tree, text_at.0, text_at.1);
    assert!(tree.edit_menu_open());
    tree.update(document(true));
    tree.compute(640.0, 480.0).unwrap();
    assert!(!tree.edit_menu_open(), "the text's closes under the modal");
    assert!(tree.key("ContextMenu").is_empty());
    assert!(
        !tree.edit_menu_open(),
        "the Menu key opens none under the modal"
    );

    tree.update(document(false));
    tree.compute(640.0, 480.0).unwrap();
    secondary_click(&mut tree, field.center().x, field.center().y);
    assert!(tree.edit_menu_open());
    tree.update(document(true));
    tree.compute(640.0, 480.0).unwrap();
    assert!(!tree.edit_menu_open(), "the field's closes under the modal");
}

#[test]
fn the_menu_closes_when_its_field_goes_or_the_window_loses_focus() {
    let mut tree = page("input", "hello", |_| {});
    secondary_click(&mut tree, 20.0, 20.0);
    assert!(tree.edit_menu_open());
    tree.blur();
    assert!(!tree.edit_menu_open());

    secondary_click(&mut tree, 20.0, 20.0);
    tree.update(root(vec![]));
    assert!(!tree.edit_menu_open());
}

#[test]
fn a_text_menu_closes_once_a_control_takes_focus_or_its_selection_goes() {
    // A field the app focuses while the text's menu is open: Select All and Copy would take
    // the field's text.
    let mut tree = page("input", "hello world", |_| {});
    let words = tree.entries["words"].rect;
    let at = (words.x0 + 2.0, words.center().y);
    secondary_click(&mut tree, at.0, at.1);
    let _ = tree.focus("field");
    assert!(!tree.choose_edit_menu_item(EditAction::SelectAll));
    assert_eq!(tree.take_edit_action(), None);

    secondary_click(&mut tree, at.0, at.1);
    choose(&mut tree, EditAction::SelectAll);
    secondary_click(&mut tree, at.0, at.1);
    let _ = tree.focus("field");
    tree.scene(1.0);
    assert!(!tree.edit_menu_open());

    // An update drops the selection the menu opened on, from this text to another one.
    let text = |id: &str, text: &str| -> Node {
        serde_json::from_value(json!({
            "id":id, "kind":"text", "text":text,
            "style":{"fontSize":14,"userSelect":"text","width":300}, "children":[]
        }))
        .unwrap()
    };
    let mut tree = Tree::new(root(vec![
        text("words", "Selectable words"),
        text("more", "More words"),
    ]));
    tree.compute(640.0, 480.0).unwrap();
    let (words, more) = (tree.entries["words"].rect, tree.entries["more"].rect);
    tree.pointer_move(words.x0 + 1.0, words.center().y);
    tree.pointer_down();
    tree.pointer_move(more.x1 - 1.0, more.center().y);
    tree.pointer_up();
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("Selectable words\nMore words")
    );
    secondary_click(&mut tree, words.x0 + 20.0, words.center().y);
    assert_eq!(enabled(&mut tree), ["copy", "selectAll"]);
    tree.update(root(vec![text("words", "Selectable words")]));
    assert_eq!(tree.selected_text(), None);
    assert!(!tree.edit_menu_open());
}

#[cfg(target_os = "windows")]
#[test]
fn a_text_menu_the_host_shows_is_no_longer_current_once_a_control_takes_focus() {
    let mut tree = page("input", "hello world", |_| {});
    let words = tree.entries["words"].rect;
    secondary_click(&mut tree, words.x0 + 2.0, words.center().y);
    let menu = tree.take_edit_menu().expect("a menu opened");
    assert!(tree.edit_menu_current(&menu));
    let _ = tree.focus("field");
    assert!(!tree.edit_menu_current(&menu));
}

#[test]
fn the_tree_draws_the_open_menu_over_the_page() {
    let mut tree = page("input", "hello", |_| {});
    secondary_click(&mut tree, 20.0, 20.0);
    let menu = tree.edit_menu_snapshot_json();
    let rect = vello::kurbo::Rect::new(
        menu["x"].as_f64().unwrap(),
        menu["y"].as_f64().unwrap(),
        menu["x"].as_f64().unwrap() + menu["width"].as_f64().unwrap(),
        menu["y"].as_f64().unwrap() + menu["height"].as_f64().unwrap(),
    );
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    let white = vello::peniko::Color::from_rgba8(255, 255, 255, 255);
    assert!(
        recorder
            .fills
            .iter()
            .any(|(color, filled)| *color == white && *filled == rect.inset(-1.0)),
        "the menu's face is filled"
    );
    let labels = recorder
        .glyph_left
        .iter()
        .filter(|&&x| x > rect.x0 && x < rect.x1)
        .count();
    assert_eq!(labels, 7, "one label per item");

    // On a platform with its own menus the host takes it: the tree draws nothing of it.
    let taken = tree.take_edit_menu().unwrap();
    assert_eq!(taken.items.len(), 7);
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    assert!(!recorder.fills.iter().any(|(_, filled)| *filled == rect));
}
