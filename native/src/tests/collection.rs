use super::*;
use crate::runtime::{ShortcutKey, hotkeys::Hotkeys, key_press};

/// A list that collects type-ahead, holding two items and a text field, beside an item outside it.
fn type_ahead_list() -> Tree {
    let item = |id: &str| node(id, "pressable", json!({"height":20,"shrink":0}), vec![]);
    let mut field = node("field", "input", json!({"width":100,"height":20}), vec![]);
    field.extra_mut().value = Some(String::new());
    let mut list = node(
        "list",
        "column",
        json!({"width":200}),
        vec![item("ant"), item("bee"), field],
    );
    list.extra_mut().report_type_ahead = true;
    let mut tree = Tree::new(root(vec![list, item("outside")]));
    tree.compute(300.0, 200.0).unwrap();
    tree
}

fn type_ahead(query: &str, target: &str) -> Event {
    json_event!({"type":"typeAhead", "id":"list", "query":query, "target":target})
}

fn multiselectable(mut root: Node) -> Node {
    root.children[0]
        .extra_mut()
        .control
        .as_mut()
        .unwrap()
        .multiselectable = true;
    root
}

#[test]
fn text_typed_on_an_item_reaches_its_collection_as_one_string_until_half_a_second_passes() {
    let mut tree = type_ahead_list();
    let _ = tree.focus("ant");
    tree.set_input_time(Some(1_000.0));
    assert_eq!(tree.type_text("B"), vec![type_ahead("B", "ant")]);
    tree.set_input_time(Some(1_400.0));
    assert_eq!(tree.type_text("e"), vec![type_ahead("Be", "ant")]);
    tree.set_input_time(Some(1_901.0));
    assert_eq!(tree.type_text("a"), vec![type_ahead("a", "ant")]);
    let _ = tree.focus("outside");
    assert!(tree.type_text("b").is_empty(), "no collection holds it");
}

#[test]
fn a_key_that_types_nothing_a_press_or_focus_coming_into_a_field_ends_the_type_ahead_string() {
    let mut tree = type_ahead_list();
    let _ = tree.focus("ant");
    tree.set_input_time(Some(1_000.0));
    assert_eq!(tree.type_text("5"), vec![type_ahead("5", "ant")]);
    // A grid's edit taking the text into its field, and back.
    let _ = tree.focus("field");
    let _ = tree.focus("ant");
    assert_eq!(tree.type_text("6"), vec![type_ahead("6", "ant")]);
    tree.key("Enter");
    assert_eq!(tree.type_text("7"), vec![type_ahead("7", "ant")]);
    tree.pointer_move(10.0, 30.0);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(tree.focused.as_deref(), Some("bee"));
    assert_eq!(tree.type_text("8"), vec![type_ahead("8", "bee")]);
    // Focus moving to the item the string names keeps it going.
    let _ = tree.focus("ant");
    assert_eq!(tree.type_text("9"), vec![type_ahead("89", "ant")]);
}

#[test]
fn space_or_shift_space_while_a_string_is_typed_is_part_of_it_and_otherwise_presses_the_item() {
    for space in ["Space", "ShiftSpace"] {
        let mut tree = type_ahead_list();
        let _ = tree.focus("bee");
        tree.set_input_time(Some(1_000.0));
        tree.type_text("n");
        tree.set_input_time(Some(1_100.0));
        assert!(tree.key(space).is_empty(), "{space}");
        assert_eq!(tree.type_text(" "), vec![type_ahead("n ", "bee")]);
        tree.set_input_time(Some(2_000.0));
        assert_eq!(
            tree.key(space),
            vec![json_event!({"type":"click", "id":"bee"})]
        );
        assert!(tree.type_text(" ").is_empty(), "a space alone is no string");
    }
}

#[test]
fn alt_with_a_letter_is_a_shortcut_not_type_ahead_except_on_macos_and_still_types_into_a_field() {
    let b = ShortcutKey {
        key: Key::Character("b".into()),
        fallback: None,
    };
    let press = |tree: &mut Tree, modifiers| {
        key_press(tree, &Hotkeys::default(), &b, modifiers, false, Some("b"))
    };
    let mut tree = type_ahead_list();
    let _ = tree.focus("ant");
    let events = press(&mut tree, ModifiersState::ALT);
    assert!(events.iter().any(|event| event["shortcut"] == "Alt+B"));
    assert_eq!(
        events.iter().any(|event| event["type"] == "typeAhead"),
        cfg!(target_os = "macos"),
        "Option types characters on macOS"
    );
    let _ = tree.focus("field");
    let events = press(&mut tree, ModifiersState::ALT);
    assert!(events.iter().any(|event| event["value"] == "b"));
}

#[test]
fn a_focus_target_hears_the_text_typed_on_it_only_with_its_own_type_ahead() {
    let mut map = node("map", "view", json!({"width":200,"height":100}), vec![]);
    map.focus_target = true;
    let mut list = node("list", "column", json!({"width":200}), vec![map]);
    list.extra_mut().report_type_ahead = true;
    let mut tree = Tree::new(root(vec![list.clone()]));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("map");
    tree.set_input_time(Some(1_000.0));
    assert!(
        tree.type_text("+").is_empty(),
        "a focus target keeps its keys from its collection"
    );

    list.children[0].extra_mut().report_type_ahead = true;
    tree.update(root(vec![list]));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("map");
    let heard =
        |query: &str| json_event!({"type":"typeAhead", "id":"map", "query":query, "target":"map"});
    assert_eq!(tree.type_text("+"), vec![heard("+")]);
    tree.set_input_time(Some(1_200.0));
    assert_eq!(tree.type_text("+"), vec![heard("++")]);
    tree.set_input_time(Some(2_000.0));
    assert_eq!(tree.type_text("-"), vec![heard("-")]);
}

#[test]
fn text_typed_in_a_field_inside_a_collection_goes_into_the_field() {
    let mut tree = type_ahead_list();
    let _ = tree.focus("field");
    let events = tree.type_text("b");
    assert_eq!(events[0]["value"], "b");
    assert!(events.iter().all(|event| event["type"] != "typeAhead"));
}

#[test]
fn shift_keys_in_a_multiselectable_grid_move_focus_and_reach_the_row_they_land_on() {
    let mut tree = Tree::new(multiselectable(virtual_grid(0..6, 0.0)));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("row-0");
    let events = tree.key("ShiftArrowDown");
    assert_eq!(tree.focused.as_deref(), Some("row-1"));
    assert!(events.contains(&json_event!({"type":"key", "id":"row-1", "key":"ShiftArrowDown"})));
    // A row the list has not mounted gets the key once it is mounted and focused.
    let events = tree.key("ShiftEnd");
    assert!(events.iter().all(|event| event["type"] != "key"));
    tree.update(multiselectable(virtual_grid(4..10, 120.0)));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-9"));
    assert!(
        tree.take_layout_events()
            .contains(&json_event!({"type":"key", "id":"row-9", "key":"ShiftEnd"}))
    );
}

#[test]
fn ctrl_space_and_select_all_reach_a_multiselectable_grids_row_and_ctrl_space_presses_others() {
    let mut tree = Tree::new(multiselectable(virtual_grid(0..6, 0.0)));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("row-2");
    for key in ["ModSpace", "SelectAll"] {
        assert_eq!(
            tree.key(key),
            vec![json_event!({"type":"key", "id":"row-2", "key":key})]
        );
    }

    let mut single = Tree::new(virtual_grid(0..6, 0.0));
    single.compute(300.0, 200.0).unwrap();
    let _ = single.focus("row-2");
    assert_eq!(
        single.key("ModSpace"),
        vec![json_event!({"type":"click", "id":"row-2"})]
    );
    single.key("ShiftArrowDown");
    assert_eq!(single.focused.as_deref(), Some("row-2"));
}
