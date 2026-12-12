use super::*;

fn field() -> Node {
    let mut field = node("field", "input", json!({"width":200,"height":30}), vec![]);
    field.extra_mut().value = Some("abc".into());
    field
}

fn plain_button(id: &str, children: Vec<Node>) -> Node {
    let mut button = node(id, "pressable", json!({"width":200,"height":30}), children);
    button.focusable = false;
    button
}

fn press(tree: &mut Tree, id: &str) -> Vec<Event> {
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
    assert!(events.contains(&json_event!({"type":"blur", "id":"field"})));
    assert!(events.contains(&json_event!({"type":"click", "id":"plain"})));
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
    assert!(events.contains(&json_event!({"type":"click", "id":"bold"})));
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
    assert!(events.contains(&json_event!({"type":"click", "id":"option"})));
    assert!(!events.iter().any(|event| event["type"] == "blur"));
    assert_eq!(tree.focused.as_deref(), Some("trigger"));
}

#[test]
fn a_focus_target_takes_focus_from_a_press_and_tab_without_clicking() {
    let mut surface = node(
        "terminal",
        "surface",
        json!({"width":200,"height":60}),
        vec![],
    );
    surface.focus_target = true;
    surface.report_keys = true;
    // Termio's pane: a non-focusable pressable around the surface keeps its click.
    let pane = plain_button("pane", vec![surface]);
    let mut tree = focused_tree(vec![field(), pane]);
    let events = press(&mut tree, "terminal");
    assert!(events.contains(&json_event!({"type":"blur", "id":"field"})));
    assert!(events.contains(&json_event!({"type":"focus", "id":"terminal"})));
    assert!(events.contains(&json_event!({"type":"click", "id":"pane"})));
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
    assert_eq!(
        tree.focused.as_deref(),
        Some("terminal"),
        "in the Tab order"
    );
}

#[test]
fn a_focusable_surface_inside_a_focusable_pressable_takes_focus_and_the_pressable_clicks() {
    let mut surface = node(
        "terminal",
        "surface",
        json!({"width":200,"height":60}),
        vec![],
    );
    surface.focus_target = true;
    let pane = node(
        "pane",
        "pressable",
        json!({"width":200,"height":60}),
        vec![surface],
    );
    let mut tree = focused_tree(vec![field(), pane]);
    let events = press(&mut tree, "terminal");
    assert!(events.contains(&json_event!({"type":"blur", "id":"field"})));
    assert!(events.contains(&json_event!({"type":"click", "id":"pane"})));
    assert_eq!(tree.focused.as_deref(), Some("terminal"));
}

#[test]
fn keep_focus_on_a_focusable_control_leaves_focus_where_it_is() {
    let mut bold = node(
        "bold",
        "pressable",
        json!({"width":200,"height":30}),
        vec![],
    );
    bold.keep_focus = true;
    let mut tree = focused_tree(vec![field(), bold]);
    let events = press(&mut tree, "bold");
    assert!(events.contains(&json_event!({"type":"click", "id":"bold"})));
    assert_eq!(tree.focused.as_deref(), Some("field"));
}

#[test]
fn a_decoration_painted_over_the_pressed_node_does_not_skip_its_keep_focus() {
    let mut toolbar = plain_button("bold", vec![]);
    toolbar.keep_focus = true;
    // Above the toolbar in paint order, outside it: what is under the pointer, not what is pressed.
    let shine = node(
        "shine",
        "view",
        json!({"position":"absolute","top":30,"left":0,"width":200,"height":30}),
        vec![],
    );
    let mut tree = focused_tree(vec![field(), toolbar, shine]);
    tree.compute(400.0, 400.0).unwrap();
    assert_eq!(tree.entries["shine"].rect, tree.entries["bold"].rect);
    let events = press(&mut tree, "bold");
    assert!(events.contains(&json_event!({"type":"click", "id":"bold"})));
    assert_eq!(tree.focused.as_deref(), Some("field"));
}

#[test]
fn a_focusable_surface_over_a_sibling_pressable_takes_focus_and_the_pressable_clicks() {
    // <Row relative><Pressable absolute inset onClick={select}/><Surface focusable/></Row>:
    // hit testing passes through the surface to the Pressable under it.
    for focusable in [false, true] {
        let mut select = node(
            "select",
            "pressable",
            json!({"position":"absolute","top":0,"left":0,"right":0,"bottom":0}),
            vec![],
        );
        select.focusable = focusable;
        let mut surface = node(
            "terminal",
            "surface",
            json!({"width":200,"height":60}),
            vec![],
        );
        surface.focus_target = true;
        let row = node(
            "row",
            "row",
            json!({"position":"relative","width":200,"height":60}),
            vec![select, surface],
        );
        let mut tree = focused_tree(vec![field(), row]);
        let events = press(&mut tree, "terminal");
        assert!(
            events.contains(&json_event!({"type":"click", "id":"select"})),
            "{focusable}"
        );
        assert_eq!(tree.focused.as_deref(), Some("terminal"), "{focusable}");
    }
}

fn press_at(tree: &mut Tree, x: f64, y: f64) -> Vec<Event> {
    tree.pointer_move(x, y);
    let mut events = tree.pointer_down();
    events.extend(tree.pointer_up());
    events.extend(tree.take_interaction_events());
    events
}

#[test]
fn a_badge_overflowing_its_control_onto_a_neighbour_leaves_focus_to_the_pressed_neighbour() {
    let neighbour = node("b", "pressable", json!({"width":100,"height":30}), vec![]);
    // Pressable A's badge (top:-6, left:-6) is painted over B's right edge.
    let badge = node(
        "badge",
        "view",
        json!({"position":"absolute","top":-6,"left":-6,"width":12,"height":12}),
        vec![],
    );
    let owner = node(
        "a",
        "pressable",
        json!({"width":100,"height":30}),
        vec![badge],
    );
    let row = node(
        "row",
        "row",
        json!({"width":200,"height":30}),
        vec![neighbour, owner],
    );
    let mut tree = focused_tree(vec![field(), row]);
    tree.compute(400.0, 400.0).unwrap();
    let a = tree.entries["a"].rect;
    let (x, y) = (a.x0 - 3.0, a.y0 + 2.0);
    let b = tree.entries["b"].rect;
    assert!(
        b.x0 < x && x < b.x1 && b.y0 < y && y < b.y1,
        "the point is on B"
    );
    let events = press_at(&mut tree, x, y);
    assert_eq!(
        tree.hover_path().last().map(String::as_str),
        Some("badge"),
        "the badge is the deepest node at the pointer"
    );
    assert!(events.contains(&json_event!({"type":"click", "id":"b"})));
    assert_eq!(tree.focused.as_deref(), Some("b"));
}

#[test]
fn a_portal_pass_through_area_does_not_hand_focus_to_its_logical_ancestors() {
    // A controlled-open tooltip's lane, a portal declared inside a focusable list row, painted
    // over the Pressable below that row.
    let mut lane = node(
        "tip-lane",
        "view",
        json!({"position":"absolute","top":30,"left":0,"width":200,"height":30,"pointerEvents":"auto"}),
        vec![],
    );
    lane.portal = true;
    let list_row = node(
        "list-row",
        "pressable",
        json!({"width":200,"height":30}),
        vec![lane],
    );
    let below = node(
        "below",
        "pressable",
        json!({"width":200,"height":30}),
        vec![],
    );
    let mut tree = focused_tree(vec![field(), list_row, below]);
    tree.compute(400.0, 400.0).unwrap();
    assert_eq!(tree.entries["tip-lane"].rect, tree.entries["below"].rect);
    let events = press(&mut tree, "below");
    assert_eq!(
        tree.hover_path(),
        vec!["tip-lane".to_string()],
        "the lane is the deepest node at the pointer"
    );
    assert!(events.contains(&json_event!({"type":"click", "id":"below"})));
    assert_eq!(tree.focused.as_deref(), Some("below"));
}

#[test]
fn a_press_on_a_modal_panel_clears_focus_without_refocusing_its_first_control() {
    let fields = |second_value: &str| {
        let mut first = node("first", "input", json!({"width":200,"height":30}), vec![]);
        first.extra_mut().value = Some(String::new());
        let mut second = node("second", "input", json!({"width":200,"height":30}), vec![]);
        second.extra_mut().value = Some(second_value.into());
        let panel = node("panel", "view", json!({"width":200,"height":60}), vec![]);
        let mut dialog = node(
            "dialog",
            "column",
            json!({"width":300,"height":200}),
            vec![first, second, panel],
        );
        dialog.modal = true;
        root(vec![dialog])
    };
    let mut tree = Tree::new(root(vec![]));
    tree.update(fields(""));
    tree.compute(400.0, 400.0).unwrap();
    assert_eq!(
        tree.focused.as_deref(),
        Some("first"),
        "an opening modal focuses its first control"
    );
    tree.focus("second");
    press(&mut tree, "panel");
    assert_eq!(tree.focused, None);
    tree.update(fields("x"));
    assert_eq!(
        tree.focused, None,
        "a patch does not refocus the first control"
    );
    tree.focus("second");
    tree.release_focus();
    tree.update(fields("y"));
    assert_eq!(tree.focused, None, "nor after app.blur()");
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
