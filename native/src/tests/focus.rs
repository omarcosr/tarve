use super::*;

fn field() -> Node {
    let mut field = node("field", "input", json!({"width":200,"height":30}), vec![]);
    field.value = Some("abc".into());
    field
}

fn plain_button(id: &str, children: Vec<Node>) -> Node {
    let mut button = node(id, "pressable", json!({"width":200,"height":30}), children);
    button.focusable = false;
    button
}

fn press(tree: &mut Tree, id: &str) -> Vec<serde_json::Value> {
    tree.compute(400.0, 400.0).unwrap();
    let rect = tree.entries[id].rect;
    tree.pointer_move(rect.x0 + 2.0, rect.y0 + 2.0);
    let mut events = tree.pointer_down();
    events.extend(tree.pointer_up());
    events.extend(tree.take_interaction_events());
    events
}

fn focused_tree(children: Vec<Node>) -> Tree {
    let mut tree = Tree::new(root(children));
    tree.compute(400.0, 400.0).unwrap();
    assert!(tree.focus("field").is_none());
    assert_eq!(tree.focused.as_deref(), Some("field"));
    tree.take_interaction_events();
    tree
}

#[test]
fn release_focus_clears_it_and_reports_the_node_without_cancelling_a_press() {
    let mut tree = focused_tree(vec![field(), plain_button("plain", vec![])]);
    assert_eq!(tree.release_focus().as_deref(), Some("field"));
    assert_eq!(tree.focused, None);
    assert!(tree.type_text("x").is_empty(), "typing reaches no field");
    assert_eq!(tree.release_focus(), None, "nothing left to release");
}

#[test]
fn focus_reports_a_focus_event_once_per_change() {
    let mut tree = Tree::new(root(vec![field()]));
    tree.compute(400.0, 400.0).unwrap();
    tree.focus("field");
    tree.focus("field");
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"focus", "id":"field"})]
    );
}

#[test]
fn pressing_a_non_focusable_pressable_blurs_the_field_and_still_clicks() {
    let mut tree = focused_tree(vec![field(), plain_button("plain", vec![])]);
    let events = press(&mut tree, "plain");
    assert!(events.contains(&json!({"type":"blur", "id":"field"})));
    assert!(events.contains(&json!({"type":"click", "id":"plain"})));
    assert_eq!(tree.focused, None);
    assert!(tree.type_text("x").is_empty());
}

#[test]
fn keep_focus_and_drag_regions_leave_focus_where_it_is() {
    let mut toolbar = plain_button("bold", vec![]);
    toolbar.keep_focus = true;
    let mut bar = node(
        "bar",
        "titlebar",
        json!({"width":200,"height":30}),
        vec![plain_button("minimize", vec![])],
    );
    bar.drag_region = true;
    let mut tree = focused_tree(vec![field(), toolbar, bar]);
    let events = press(&mut tree, "bold");
    assert!(events.contains(&json!({"type":"click", "id":"bold"})));
    assert_eq!(tree.focused.as_deref(), Some("field"));
    press(&mut tree, "minimize");
    assert_eq!(tree.focused.as_deref(), Some("field"));
}

#[test]
fn a_press_inside_a_focusable_control_focuses_that_ancestor() {
    // A select: its popup's options cannot take focus, the trigger around them can.
    let option = plain_button("option", vec![]);
    let mut popup = node(
        "popup",
        "scroll",
        json!({"position":"absolute","top":40,"left":0,"width":200,"height":40}),
        vec![option],
    );
    popup.portal = true;
    let trigger = node(
        "trigger",
        "pressable",
        json!({"width":200,"height":30}),
        vec![popup],
    );
    let mut tree = Tree::new(root(vec![trigger]));
    tree.compute(400.0, 400.0).unwrap();
    tree.focus("trigger");
    tree.take_interaction_events();
    let events = press(&mut tree, "option");
    assert!(events.contains(&json!({"type":"click", "id":"option"})));
    assert!(!events.iter().any(|event| event["type"] == "blur"));
    assert_eq!(tree.focused.as_deref(), Some("trigger"));
}

#[test]
fn a_focus_target_takes_focus_from_a_press_and_tab_without_clicking() {
    let mut surface = node("terminal", "surface", json!({"width":200,"height":60}), vec![]);
    surface.focus_target = true;
    surface.report_keys = true;
    // Termio's pane: a non-focusable pressable around the surface keeps its click.
    let pane = plain_button("pane", vec![surface]);
    let mut tree = focused_tree(vec![field(), pane]);
    let events = press(&mut tree, "terminal");
    assert!(events.contains(&json!({"type":"blur", "id":"field"})));
    assert!(events.contains(&json!({"type":"focus", "id":"terminal"})));
    assert!(events.contains(&json!({"type":"click", "id":"pane"})));
    assert_eq!(tree.focused.as_deref(), Some("terminal"));
    assert!(tree.key("Enter").is_empty(), "Enter is no click");
    assert!(tree.key("Space").is_empty(), "Space is no click");
    assert!(tree.type_text("ls").is_empty());
    let keys: Vec<_> = tree
        .take_interaction_events()
        .into_iter()
        .filter(|event| event["type"] == "key")
        .map(|event| event["key"].clone())
        .collect();
    assert_eq!(keys, vec![json!("Enter"), json!("Space")]);
    tree.key("ShiftTab");
    assert_eq!(tree.focused.as_deref(), Some("field"));
    tree.key("Tab");
    assert_eq!(tree.focused.as_deref(), Some("terminal"), "in the Tab order");
}

#[test]
fn escape_names_the_focused_node_and_fields_report_keys() {
    let mut reporting = field();
    reporting.report_keys = true;
    let mut tree = focused_tree(vec![reporting]);
    assert_eq!(
        tree.escape(),
        vec![json!({"type":"escape", "target":"field"})]
    );
    assert_eq!(tree.focused.as_deref(), Some("field"), "Escape keeps focus");
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"key", "id":"field", "key":"Escape"})]
    );
    tree.release_focus();
    assert_eq!(tree.escape(), vec![json!({"type":"escape", "target":null})]);
}
