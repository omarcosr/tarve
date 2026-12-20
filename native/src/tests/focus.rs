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

fn clicked(events: &[Event], id: &str) -> bool {
    events
        .iter()
        .any(|event| event.kind() == "click" && event["id"] == id)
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
    assert!(clicked(&events, "plain"));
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
    assert!(clicked(&events, "bold"));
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
    assert!(clicked(&events, "option"));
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
    assert!(clicked(&events, "pane"));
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
    assert!(clicked(&events, "pane"));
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
    assert!(clicked(&events, "bold"));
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
    assert!(clicked(&events, "bold"));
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
        assert!(clicked(&events, "select"), "{focusable}");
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
    assert!(clicked(&events, "b"));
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
    assert!(clicked(&events, "below"));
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

#[test]
fn navigate_focus_moves_to_the_nearest_node_that_way_and_presses_the_focused_one() {
    use crate::protocol::FocusNavigation::*;
    let button =
        |id: &str, width: f64| node(id, "button", json!({"width":width,"height":40}), vec![]);
    let row = |id: &str, children: Vec<Node>| {
        node(id, "view", json!({"direction":"row","gap":20}), children)
    };
    // a b
    // c d
    // wide (under both columns)
    let page = || {
        let mut tree = Tree::new(root(vec![
            row("top", vec![button("a", 100.0), button("b", 100.0)]),
            row("middle", vec![button("c", 100.0), button("d", 100.0)]),
            button("wide", 220.0),
        ]));
        tree.compute(400.0, 400.0).unwrap();
        tree
    };
    let mut tree = page();
    let focused_after = |tree: &mut Tree, action| {
        let mut events = tree.navigate_focus(action);
        events.extend(tree.take_interaction_events());
        (tree.focused.clone(), events)
    };
    let (focused, events) = focused_after(&mut tree, Down);
    assert_eq!(
        focused.as_deref(),
        Some("a"),
        "nothing focused: the nearest the window's top left"
    );
    assert!(events.contains(&json_event!({"type":"focus", "id":"a"})));
    assert!(
        tree.focus_visible,
        "the focus ring shows, as for a keyboard move"
    );
    assert_eq!(focused_after(&mut tree, Right).0.as_deref(), Some("b"));
    assert_eq!(
        focused_after(&mut tree, Down).0.as_deref(),
        Some("d"),
        "the one below, not the first of the next row"
    );
    assert_eq!(focused_after(&mut tree, Left).0.as_deref(), Some("c"));
    assert_eq!(focused_after(&mut tree, Down).0.as_deref(), Some("wide"));
    assert_eq!(
        focused_after(&mut tree, Up).0.as_deref(),
        Some("c"),
        "as near as d: the first of the Tab order"
    );
    assert_eq!(focused_after(&mut tree, Up).0.as_deref(), Some("a"));
    let (focused, events) = focused_after(&mut tree, Up);
    assert_eq!(focused.as_deref(), Some("a"), "nothing above: focus stays");
    assert!(events.is_empty());
    assert_eq!(
        focused_after(&mut tree, Next).0.as_deref(),
        Some("b"),
        "next: Tab"
    );
    assert_eq!(
        focused_after(&mut tree, Previous).0.as_deref(),
        Some("a"),
        "previous: Shift+Tab"
    );
    let (_, events) = focused_after(&mut tree, Activate);
    assert!(clicked(&events, "a"), "activate: Enter presses it");
    assert_eq!(
        tree.navigate_focus(Cancel),
        vec![json!({"type":"escape", "target":"a"})]
    );
    let mut tree = page();
    assert_eq!(
        focused_after(&mut tree, Up).0.as_deref(),
        Some("wide"),
        "nothing focused, up: the nearest the window's bottom right"
    );
}

fn with_control(mut node: Node, control: serde_json::Value) -> Node {
    node.extra_mut().control = Some(serde_json::from_value(control).unwrap());
    node
}

/// `controls` in a column, with a button to the right of it.
fn beside_a_button(controls: Vec<Node>) -> Tree {
    let mut tree = Tree::new(root(vec![node(
        "row",
        "view",
        json!({"direction":"row","gap":20}),
        vec![
            node("controls", "column", json!({"width":200}), controls),
            node("beside", "button", json!({"width":100,"height":40}), vec![]),
        ],
    )]));
    tree.compute(400.0, 400.0).unwrap();
    tree
}

/// `control` with a button below it and one to its right.
fn around(control: Node) -> Tree {
    let button = |id: &str| node(id, "button", json!({"width":100,"height":40}), vec![]);
    let mut tree = Tree::new(root(vec![node(
        "row",
        "view",
        json!({"direction":"row","gap":20}),
        vec![
            node(
                "left",
                "column",
                json!({"gap":20}),
                vec![control, button("below")],
            ),
            button("beside"),
        ],
    )]));
    tree.compute(600.0, 400.0).unwrap();
    tree
}

/// Group `id` (`role`) of `items` (`item_role`, the first chosen), in a row or a column.
fn group(id: &str, role: &str, item_role: &str, row: bool, items: &[&str]) -> Node {
    let items = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            with_control(
                node(item, "pressable", json!({"width":80,"height":30}), vec![]),
                json!({"role":item_role,"group":id,"label":item,"checked":index == 0,"selected":index == 0}),
            )
        })
        .collect();
    let (direction, orientation) = if row {
        ("row", "horizontal")
    } else {
        ("column", "vertical")
    };
    with_control(
        node(id, "view", json!({"direction":direction}), items),
        json!({"role":role,"orientation":orientation}),
    )
}

fn focus_quietly(tree: &mut Tree, id: &str) {
    let _ = tree.focus(id);
    tree.take_interaction_events();
}

/// Where focus is after `action`, and what it gave (queued `onKeyDown` events too).
fn navigated(
    tree: &mut Tree,
    action: crate::protocol::FocusNavigation,
) -> (Option<String>, Vec<Event>) {
    let mut events = tree.navigate_focus(action);
    events.extend(tree.take_interaction_events());
    (tree.focused.clone(), events)
}

/// `navigated`, for keyboard `key`.
fn keyed(tree: &mut Tree, key: &str) -> (Option<String>, Vec<Event>) {
    let mut events = tree.key(key);
    events.extend(tree.take_interaction_events());
    (tree.focused.clone(), events)
}

fn key_events(events: &[Event]) -> Vec<Event> {
    events
        .iter()
        .filter(|event| event.kind() == "key")
        .cloned()
        .collect()
}

#[test]
fn navigate_focus_moves_along_tabs_without_wrapping_and_leaves_them_past_the_end_or_across() {
    use crate::protocol::FocusNavigation::*;
    let mut tree = around(group("tabs", "tablist", "tab", true, &["a", "b", "c"]));
    focus_quietly(&mut tree, "a");
    let (focused, events) = navigated(&mut tree, Right);
    assert_eq!(focused.as_deref(), Some("b"));
    assert!(clicked(&events, "b"), "chosen, as ArrowRight chooses it");
    assert_eq!(navigated(&mut tree, Right).0.as_deref(), Some("c"));
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("beside"),
        "past the last tab, not round to the first"
    );
    focus_quietly(&mut tree, "a");
    assert_eq!(
        navigated(&mut tree, Left),
        (Some("a".into()), vec![]),
        "nothing before the first: no wrap to the last"
    );
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("below"),
        "across the row of tabs"
    );
    focus_quietly(&mut tree, "c");
    let (focused, events) = keyed(&mut tree, "ArrowRight");
    assert_eq!(
        focused.as_deref(),
        Some("a"),
        "the keyboard's arrows wrap as before"
    );
    assert!(clicked(&events, "a"));
    assert_eq!(
        keyed(&mut tree, "ArrowDown").0.as_deref(),
        Some("b"),
        "and move along on all four"
    );
}

#[test]
fn navigate_focus_moves_down_radios_without_wrapping_and_leaves_them_past_the_end_or_across() {
    use crate::protocol::FocusNavigation::*;
    let mut tree = around(group(
        "choices",
        "radiogroup",
        "radio",
        false,
        &["r1", "r2", "r3"],
    ));
    focus_quietly(&mut tree, "r1");
    let (focused, events) = navigated(&mut tree, Down);
    assert_eq!(focused.as_deref(), Some("r2"));
    assert!(clicked(&events, "r2"), "chosen, as ArrowDown chooses it");
    assert_eq!(navigated(&mut tree, Down).0.as_deref(), Some("r3"));
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("below"),
        "past the last radio"
    );
    focus_quietly(&mut tree, "r1");
    assert_eq!(
        navigated(&mut tree, Up),
        (Some("r1".into()), vec![]),
        "no wrap to the last"
    );
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("beside"),
        "across the column of radios"
    );
    focus_quietly(&mut tree, "r3");
    let (focused, events) = keyed(&mut tree, "ArrowDown");
    assert_eq!(
        focused.as_deref(),
        Some("r1"),
        "the keyboard's arrows wrap as before"
    );
    assert!(clicked(&events, "r1"));
    assert_eq!(
        keyed(&mut tree, "ArrowRight").0.as_deref(),
        Some("r2"),
        "and move along on all four"
    );
}

#[test]
fn navigate_focus_moves_along_a_toggle_group_without_wrapping_and_leaves_it_past_the_end_or_across()
{
    use crate::protocol::FocusNavigation::*;
    let mut tree = around(group(
        "styles",
        "togglegroup",
        "toggle",
        true,
        &["bold", "italic"],
    ));
    focus_quietly(&mut tree, "bold");
    let (focused, events) = navigated(&mut tree, Right);
    assert_eq!(focused.as_deref(), Some("italic"));
    assert!(
        !clicked(&events, "italic"),
        "a toggle takes focus without being pressed"
    );
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("beside"),
        "past the last toggle"
    );
    focus_quietly(&mut tree, "bold");
    assert_eq!(
        navigated(&mut tree, Left),
        (Some("bold".into()), vec![]),
        "no wrap to the last"
    );
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("below"),
        "across the row"
    );
    focus_quietly(&mut tree, "italic");
    assert_eq!(
        keyed(&mut tree, "ArrowRight").0.as_deref(),
        Some("bold"),
        "the keyboard's arrows wrap as before"
    );
    assert_eq!(
        keyed(&mut tree, "ArrowDown").0.as_deref(),
        Some("italic"),
        "and move along on all four"
    );
}

#[test]
fn navigate_focus_steps_a_slider_only_along_it_and_leaves_it_at_its_end_or_across() {
    use crate::protocol::FocusNavigation::*;
    let mut tree = around(with_control(
        node("volume", "slider", json!({"width":160,"height":24}), vec![]),
        json!({"role":"slider","value":9,"min":0,"max":10,"step":1}),
    ));
    focus_quietly(&mut tree, "volume");
    let step = |value: f64| {
        (
            Some("volume".to_string()),
            vec![json_event!({"type":"valueChange", "id":"volume", "value":value})],
        )
    };
    assert_eq!(navigated(&mut tree, Right), step(10.0));
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("beside"),
        "at its maximum, Right moves on"
    );
    focus_quietly(&mut tree, "volume");
    assert_eq!(navigated(&mut tree, Left), step(9.0));
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("below"),
        "a horizontal slider does not step on Down"
    );
    focus_quietly(&mut tree, "volume");
    assert_eq!(
        keyed(&mut tree, "ArrowUp"),
        step(10.0),
        "the keyboard's Up steps it as before"
    );
    assert_eq!(
        keyed(&mut tree, "ArrowRight"),
        (Some("volume".into()), vec![]),
        "and Right at its maximum stays"
    );
}

#[test]
fn navigate_focus_moves_off_a_closed_select_and_an_on_key_down_target_and_activate_reaches_them() {
    use crate::protocol::FocusNavigation::*;
    let select = |expanded: bool| {
        with_control(
            node(
                "team",
                "pressable",
                json!({"width":200,"height":30}),
                vec![],
            ),
            json!({"role":"select","label":"Team","expanded":expanded}),
        )
    };
    let mut tree = around(select(false));
    focus_quietly(&mut tree, "team");
    let (focused, events) = navigated(&mut tree, Down);
    assert_eq!(focused.as_deref(), Some("below"));
    assert!(
        key_events(&events).is_empty(),
        "its widget does not get ArrowDown (it would change the value)"
    );
    focus_quietly(&mut tree, "team");
    assert_eq!(navigated(&mut tree, Right).0.as_deref(), Some("beside"));
    focus_quietly(&mut tree, "team");
    assert!(
        clicked(&navigated(&mut tree, Activate).1, "team"),
        "A opens it"
    );
    assert_eq!(
        keyed(&mut tree, "ArrowDown").1,
        vec![json!({"type":"key", "id":"team", "key":"ArrowDown"})],
        "the keyboard's Down reaches it as before"
    );
    let mut tree = around(select(true));
    focus_quietly(&mut tree, "team");
    assert_eq!(
        navigated(&mut tree, Down),
        (
            Some("team".into()),
            vec![json_event!({"type":"key", "id":"team", "key":"ArrowDown"})]
        ),
        "open, its list takes the D-pad"
    );

    let mut terminal = node(
        "terminal",
        "surface",
        json!({"width":200,"height":60}),
        vec![],
    );
    terminal.focus_target = true;
    terminal.report_keys = true;
    let mut tree = around(terminal);
    focus_quietly(&mut tree, "terminal");
    let (focused, events) = navigated(&mut tree, Right);
    assert_eq!(focused.as_deref(), Some("beside"));
    assert!(
        key_events(&events).is_empty(),
        "onKeyDown does not get ArrowRight"
    );
    focus_quietly(&mut tree, "terminal");
    assert_eq!(navigated(&mut tree, Down).0.as_deref(), Some("below"));
    focus_quietly(&mut tree, "terminal");
    assert_eq!(
        key_events(&navigated(&mut tree, Activate).1),
        vec![json!({"type":"key", "id":"terminal", "key":"Enter"})],
        "A reaches onKeyDown as Enter"
    );
    assert_eq!(
        keyed(&mut tree, "ArrowRight"),
        (
            Some("terminal".into()),
            vec![json_event!({"type":"key", "id":"terminal", "key":"ArrowRight"})]
        ),
        "the keyboard's arrows reach it as before"
    );
}

#[test]
fn navigate_focus_left_and_right_on_an_open_select_do_what_its_keys_do() {
    use crate::protocol::FocusNavigation::*;
    let mut tree = around(with_control(
        node(
            "team",
            "pressable",
            json!({"width":200,"height":30}),
            vec![],
        ),
        json!({"role":"select","label":"Team","expanded":true}),
    ));
    focus_quietly(&mut tree, "team");
    for (action, key) in [(Right, "ArrowRight"), (Left, "ArrowLeft")] {
        let keyboard = keyed(&mut tree, key);
        assert_eq!(
            keyboard,
            (Some("team".into()), vec![]),
            "{key} does nothing on it"
        );
        assert_eq!(
            navigated(&mut tree, action),
            keyboard,
            "nor does the D-pad's {key}"
        );
    }
}

/// Group `id` (`role`) of `rows` of items (`item_role`), one row under the other.
fn grid_group(id: &str, role: &str, item_role: &str, rows: &[&[&str]]) -> Node {
    let rows = rows
        .iter()
        .enumerate()
        .map(|(index, items)| {
            let items = items
                .iter()
                .map(|item| {
                    with_control(
                        node(item, "pressable", json!({"width":80,"height":30}), vec![]),
                        json!({"role":item_role,"group":id,"label":item}),
                    )
                })
                .collect();
            node(
                &format!("{id}-{index}"),
                "view",
                json!({"direction":"row"}),
                items,
            )
        })
        .collect();
    with_control(node(id, "view", json!({}), rows), json!({"role":role}))
}

#[test]
fn navigate_focus_moves_through_a_date_grid_to_the_day_that_way_and_leaves_it_past_its_edges() {
    use crate::protocol::FocusNavigation::*;
    let mut tree = around(grid_group(
        "month",
        "grid",
        "gridcell",
        &[&["d1", "d2", "d3"], &["d4", "d5", "d6"]],
    ));
    focus_quietly(&mut tree, "d1");
    assert_eq!(navigated(&mut tree, Right).0.as_deref(), Some("d2"));
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("d5"),
        "the day below, not the next in order"
    );
    assert_eq!(navigated(&mut tree, Right).0.as_deref(), Some("d6"));
    assert_eq!(navigated(&mut tree, Up).0.as_deref(), Some("d3"));
    assert_eq!(navigated(&mut tree, Left).0.as_deref(), Some("d2"));
    let (focused, events) = navigated(&mut tree, Left);
    assert_eq!(focused.as_deref(), Some("d1"));
    assert!(key_events(&events).is_empty(), "its widget gets no arrow");
    assert_eq!(
        navigated(&mut tree, Left),
        (Some("d1".into()), vec![]),
        "nothing before the first: no wrap"
    );
    assert_eq!(navigated(&mut tree, Up), (Some("d1".into()), vec![]));
    focus_quietly(&mut tree, "d3");
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("beside"),
        "past the last column"
    );
    focus_quietly(&mut tree, "d5");
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("below"),
        "past the last row"
    );
    focus_quietly(&mut tree, "d2");
    assert_eq!(
        keyed(&mut tree, "ArrowDown"),
        (
            Some("d2".into()),
            vec![json_event!({"type":"key", "id":"d2", "key":"ArrowDown"})]
        ),
        "the keyboard's arrows go to its widget as before"
    );
}

/// A DatePicker as core builds it, open: its trigger, and under it in a portal the Calendar of
/// March 2026 from Monday (six empty cells, then the days; the 9th disabled, the 11th chosen),
/// its first three weeks.
fn date_picker() -> Tree {
    let grid = "date-calendar-grid";
    let in_grid = |mut node: Node, control: serde_json::Value| {
        node.extra_mut().roving_group = grid.into();
        let mut control = control;
        control["group"] = json!(grid);
        with_control(node, control)
    };
    let cell = |index: usize| {
        let Some(day) = index.checked_sub(6).map(|day| day + 1) else {
            return in_grid(
                node(
                    &format!("leading-{index}"),
                    "view",
                    json!({"width":34,"height":34}),
                    vec![],
                ),
                json!({"role":"gridcell"}),
            );
        };
        let date = format!("2026-03-{day:02}");
        let mut day_cell = in_grid(
            node(
                &format!("date-calendar-day-{date}"),
                "pressable",
                json!({"width":34,"minWidth":34,"height":34,"padding":0,"shrink":0}),
                vec![],
            ),
            json!({"role":"gridcell","label":date,"selected":day == 11}),
        );
        day_cell.disabled = day == 9;
        day_cell
    };
    let row = |id: String, cells: Vec<Node>| {
        in_grid(
            node(
                &id,
                "view",
                json!({"display":"grid","columns":7,"gap":4}),
                cells,
            ),
            json!({"role":"row"}),
        )
    };
    let weekdays = (0..7)
        .map(|day| {
            with_control(
                node(
                    &format!("weekday-{day}"),
                    "view",
                    json!({"width":34,"height":16}),
                    vec![],
                ),
                json!({"role":"columnheader"}),
            )
        })
        .collect();
    let weeks = (0..3)
        .map(|week| {
            row(
                format!("week-{week}"),
                (week * 7..week * 7 + 7).map(cell).collect(),
            )
        })
        .collect();
    let header = node(
        "date-calendar-header",
        "view",
        json!({"direction":"row","align":"center","justify":"between"}),
        vec![
            node(
                "date-calendar-previous",
                "button",
                json!({"width":32,"minWidth":32,"height":32,"padding":0}),
                vec![],
            ),
            node(
                "date-calendar-label",
                "text",
                json!({"fontSize":14}),
                vec![],
            ),
            node(
                "date-calendar-next",
                "button",
                json!({"width":32,"minWidth":32,"height":32,"padding":0}),
                vec![],
            ),
        ],
    );
    let grid = with_control(
        node(
            grid,
            "column",
            json!({"gap":10}),
            vec![
                row("weekdays".into(), weekdays),
                node("weeks", "column", json!({"gap":4}), weeks),
            ],
        ),
        json!({"role":"grid","label":"March 2026"}),
    );
    let mut calendar = node(
        "date-calendar",
        "column",
        json!({"gap":10,"width":270,"padding":12,"borderWidth":1,"position":"absolute","top":42,"left":0,"zIndex":100}),
        vec![header, grid],
    );
    calendar.portal = true;
    let mut tree = Tree::new(root(vec![node(
        "date",
        "view",
        json!({"position":"relative","width":270}),
        vec![
            node(
                "date-trigger",
                "button",
                json!({"width":"100%","height":36}),
                vec![],
            ),
            calendar,
        ],
    )]));
    tree.compute(600.0, 400.0).unwrap();
    tree
}

#[test]
fn navigate_focus_reaches_a_date_pickers_days_and_moves_between_them_as_they_lie() {
    use crate::protocol::FocusNavigation::*;
    let day = |day: u32| Some(format!("date-calendar-day-2026-03-{day:02}"));
    let mut tree = date_picker();
    focus_quietly(&mut tree, "date-trigger");
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("date-calendar-previous"),
        "as near as the next month's: the first of the Tab order"
    );
    assert_eq!(
        navigated(&mut tree, Down).0,
        day(11),
        "into the days at the chosen one"
    );
    assert_eq!(navigated(&mut tree, Right).0, day(12));
    assert_eq!(navigated(&mut tree, Up).0, day(5), "a week back");
    assert_eq!(navigated(&mut tree, Left).0, day(4));
    assert_eq!(navigated(&mut tree, Down).0, day(11));
    assert_eq!(navigated(&mut tree, Left).0, day(10));
    focus_quietly(&mut tree, "date-calendar-day-2026-03-02");
    assert_eq!(
        navigated(&mut tree, Down).0,
        day(10),
        "past the disabled 9th below"
    );
    focus_quietly(&mut tree, "date-calendar-day-2026-03-01");
    assert_eq!(
        navigated(&mut tree, Up).0.as_deref(),
        Some("date-calendar-next"),
        "over the first week: out to the month button above it"
    );
    focus_quietly(&mut tree, "date-calendar-day-2026-03-11");
    assert_eq!(
        keyed(&mut tree, "ArrowRight"),
        (
            day(11),
            vec![
                json_event!({"type":"key", "id":"date-calendar-day-2026-03-11", "key":"ArrowRight"})
            ]
        ),
        "the keyboard's arrows go to the Calendar as before"
    );
}

/// A NavigationMenu as core builds it, `open` showing its links: the triggers in a horizontal
/// navigation row, an open one's links under it in a portal, all one roving group.
fn navigation_menu(open: &str) -> Tree {
    let entry = |id: &str, style: serde_json::Value, expanded: Option<bool>| {
        let mut control = json!({"role":"menuitem","group":"nav","label":id});
        if let Some(expanded) = expanded {
            control["expanded"] = json!(expanded);
        }
        let mut entry = with_control(node(id, "pressable", style, vec![]), control);
        entry.extra_mut().roving_group = "nav".into();
        entry
    };
    let item = |trigger: &str, links: &[&str]| {
        let expanded = (!links.is_empty()).then_some(trigger == open);
        let mut children = vec![entry(trigger, json!({"width":90,"minHeight":36}), expanded)];
        if trigger == open {
            let links = links
                .iter()
                .map(|link| entry(link, json!({"minHeight":40,"padding":8}), None))
                .collect();
            let mut content = node(
                &format!("{trigger}-content"),
                "column",
                json!({"position":"absolute","top":"100%","left":0,"minWidth":240,"padding":6,"gap":2,"zIndex":1000}),
                links,
            );
            content.portal = true;
            children.push(content);
        }
        node(
            &format!("{trigger}-item"),
            "column",
            json!({"position":"relative"}),
            children,
        )
    };
    let nav = with_control(
        node(
            "nav",
            "view",
            json!({"direction":"row","gap":4,"position":"relative"}),
            vec![
                item("home", &[]),
                item("learn", &["intro", "guide"]),
                item("docs", &["api", "faq"]),
            ],
        ),
        json!({"role":"navigation","orientation":"horizontal"}),
    );
    let mut tree = Tree::new(root(vec![nav]));
    tree.compute(600.0, 400.0).unwrap();
    tree
}

#[test]
fn navigate_focus_goes_down_an_open_navigation_menus_links_and_on_to_the_next_trigger() {
    use crate::protocol::FocusNavigation::*;
    let mut tree = navigation_menu("learn");
    focus_quietly(&mut tree, "learn");
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("docs"),
        "the next trigger, not past it"
    );
    focus_quietly(&mut tree, "learn");
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("intro"),
        "its open links"
    );
    assert_eq!(navigated(&mut tree, Down).0.as_deref(), Some("guide"));
    assert_eq!(
        navigated(&mut tree, Down),
        (Some("guide".into()), vec![]),
        "no wrap"
    );
    let mut tree = navigation_menu("docs");
    focus_quietly(&mut tree, "docs");
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("api"),
        "the last trigger's links too"
    );
    assert_eq!(navigated(&mut tree, Down).0.as_deref(), Some("faq"));
    focus_quietly(&mut tree, "home");
    assert_eq!(
        keyed(&mut tree, "ArrowRight").0.as_deref(),
        Some("learn"),
        "the keyboard's arrows as before"
    );
}

#[test]
fn navigate_focus_moves_through_a_two_by_two_group_as_its_items_lie() {
    use crate::protocol::FocusNavigation::*;
    for (role, item_role, chooses) in [
        ("radiogroup", "radio", true),
        ("togglegroup", "toggle", false),
    ] {
        let mut tree = around(grid_group(
            "two",
            role,
            item_role,
            &[&["a", "b"], &["c", "d"]],
        ));
        focus_quietly(&mut tree, "a");
        let (focused, events) = navigated(&mut tree, Down);
        assert_eq!(
            focused.as_deref(),
            Some("c"),
            "{role}: the one below, not the next in order"
        );
        assert_eq!(
            clicked(&events, "c"),
            chooses,
            "{role}: chosen as its arrow keys choose"
        );
        assert_eq!(navigated(&mut tree, Right).0.as_deref(), Some("d"));
        assert_eq!(navigated(&mut tree, Up).0.as_deref(), Some("b"));
        assert_eq!(navigated(&mut tree, Left).0.as_deref(), Some("a"));
        focus_quietly(&mut tree, "b");
        assert_eq!(
            navigated(&mut tree, Right).0.as_deref(),
            Some("beside"),
            "{role}: out on the right"
        );
        focus_quietly(&mut tree, "c");
        assert_eq!(
            navigated(&mut tree, Down).0.as_deref(),
            Some("below"),
            "{role}: out at the bottom"
        );
        focus_quietly(&mut tree, "a");
        assert_eq!(
            keyed(&mut tree, "ArrowDown").0.as_deref(),
            Some("b"),
            "{role}: the keyboard's arrows in order as before"
        );
    }
}

#[test]
fn navigate_focus_opens_a_closed_tree_item_on_right_closes_an_open_one_on_left_else_moves_on() {
    use crate::protocol::FocusNavigation::*;
    let item = |id: &str, expanded: Option<bool>, depth: f64| {
        let mut control = json!({"role":"treeitem","group":"files","label":id});
        if let Some(expanded) = expanded {
            control["expanded"] = json!(expanded);
        }
        with_control(
            node(
                id,
                "pressable",
                json!({"width":200,"height":32,"padding":{"left":6.0 + depth * 18.0}}),
                vec![],
            ),
            control,
        )
    };
    let tree_view = with_control(
        node(
            "files",
            "column",
            json!({"gap":1}),
            vec![
                item("src", Some(false), 0.0),
                item("docs", Some(true), 0.0),
                item("guide", None, 1.0),
            ],
        ),
        json!({"role":"tree","orientation":"vertical"}),
    );
    let mut tree = around(tree_view);
    let key = |id: &str, key: &str| vec![json_event!({"type":"key", "id":id, "key":key})];
    focus_quietly(&mut tree, "src");
    assert_eq!(
        navigated(&mut tree, Right),
        (Some("src".into()), key("src", "ArrowRight")),
        "a closed item opens"
    );
    assert_eq!(
        navigated(&mut tree, Left),
        (Some("src".into()), vec![]),
        "closed, Left moves on: nothing there"
    );
    assert_eq!(navigated(&mut tree, Down).0.as_deref(), Some("docs"));
    assert_eq!(
        navigated(&mut tree, Left),
        (Some("docs".into()), key("docs", "ArrowLeft")),
        "an open item closes"
    );
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("beside"),
        "open, Right moves on"
    );
    focus_quietly(&mut tree, "guide");
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("beside"),
        "a leaf moves on"
    );
    focus_quietly(&mut tree, "guide");
    assert_eq!(
        navigated(&mut tree, Left),
        (Some("guide".into()), vec![]),
        "a leaf gets no Left"
    );
    assert_eq!(navigated(&mut tree, Up).0.as_deref(), Some("docs"));
    focus_quietly(&mut tree, "guide");
    assert_eq!(
        keyed(&mut tree, "ArrowLeft"),
        (Some("guide".into()), key("guide", "ArrowLeft")),
        "the keyboard's go to its widget as before"
    );
}

#[test]
fn navigate_focus_opens_a_right_to_left_tree_item_on_left_and_closes_it_on_right() {
    use crate::protocol::FocusNavigation::*;
    let item = |id: &str, expanded: bool| {
        with_control(
            node(
                id,
                "pressable",
                json!({"width":200,"height":32,"textDirection":"rtl"}),
                vec![],
            ),
            json!({"role":"treeitem","group":"files","label":id,"expanded":expanded}),
        )
    };
    let tree_view = with_control(
        node(
            "files",
            "column",
            json!({"gap":1}),
            vec![item("src", false), item("docs", true)],
        ),
        json!({"role":"tree","orientation":"vertical"}),
    );
    let mut tree = around(tree_view);
    let key = |id: &str, key: &str| vec![json_event!({"type":"key", "id":id, "key":key})];
    focus_quietly(&mut tree, "src");
    assert_eq!(
        navigated(&mut tree, Left),
        (Some("src".into()), key("src", "ArrowLeft")),
        "closed, Left opens it"
    );
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("beside"),
        "and Right moves on"
    );
    focus_quietly(&mut tree, "docs");
    assert_eq!(
        navigated(&mut tree, Right),
        (Some("docs".into()), key("docs", "ArrowRight")),
        "open, Right closes it"
    );
}

#[test]
fn navigate_focus_skips_what_a_scroll_area_it_is_not_in_hides() {
    use crate::protocol::FocusNavigation::Right;
    let rows = (0..10)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "pressable",
                json!({"width":160,"height":30,"shrink":0}),
                vec![],
            )
        })
        .collect();
    let mut list = node(
        "list",
        "scroll",
        json!({"width":200,"height":100,"shrink":0}),
        rows,
    );
    list.scroll_orientation = "vertical".into();
    let side = node(
        "left",
        "column",
        json!({"width":100}),
        vec![
            node("gap", "view", json!({"height":150,"shrink":0}), vec![]),
            node(
                "side",
                "button",
                json!({"width":100,"height":30,"shrink":0}),
                vec![],
            ),
        ],
    );
    let mut tree = Tree::new(root(vec![node(
        "row",
        "view",
        json!({"direction":"row","gap":20}),
        vec![side, list],
    )]));
    tree.compute(400.0, 400.0).unwrap();
    focus_quietly(&mut tree, "side");
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("row-3"),
        "the lowest row the list shows, not row-5 level with it below the list's view"
    );
}

#[test]
fn navigate_focus_skips_what_a_box_clipping_its_overflow_hides_unless_it_holds_focus() {
    use crate::protocol::FocusNavigation::{Down, Right};
    let cards = (0..5)
        .map(|index| {
            node(
                &format!("card-{index}"),
                "button",
                json!({"width":80,"height":40,"shrink":0}),
                vec![],
            )
        })
        .collect();
    let mut tree = Tree::new(root(vec![
        node(
            "bar",
            "view",
            json!({"direction":"row","height":40}),
            vec![
                node("gap", "view", json!({"width":300,"shrink":0}), vec![]),
                node(
                    "menu",
                    "button",
                    json!({"width":80,"height":40,"shrink":0}),
                    vec![],
                ),
            ],
        ),
        node(
            "carousel",
            "view",
            json!({"direction":"row","width":200,"overflow":"hidden"}),
            cards,
        ),
    ]));
    tree.compute(400.0, 400.0).unwrap();
    focus_quietly(&mut tree, "menu");
    assert_eq!(
        navigated(&mut tree, Down).0.as_deref(),
        Some("card-2"),
        "the card partly shown, not card-4 under it past the carousel's edge"
    );
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("card-3"),
        "inside it, its own edge cuts nothing"
    );
}

#[test]
fn navigate_focus_skips_a_group_member_a_box_clipping_its_overflow_hides() {
    use crate::protocol::FocusNavigation::Right;
    let toggle = |id: &str, checked: bool| {
        with_control(
            node(
                id,
                "pressable",
                json!({"width":80,"height":30,"shrink":0}),
                vec![],
            ),
            json!({"role":"toggle","group":"styles","label":id,"checked":checked}),
        )
    };
    let collapsed = node(
        "collapsed",
        "view",
        json!({"width":0,"overflow":"hidden"}),
        vec![toggle("italic", false)],
    );
    let styles = with_control(
        node(
            "styles",
            "view",
            json!({"direction":"row"}),
            vec![toggle("bold", true), collapsed, toggle("underline", false)],
        ),
        json!({"role":"togglegroup","orientation":"horizontal"}),
    );
    let mut tree = around(styles);
    focus_quietly(&mut tree, "bold");
    assert_eq!(
        navigated(&mut tree, Right).0.as_deref(),
        Some("underline"),
        "past the hidden italic"
    );
}

#[test]
fn navigate_focus_moves_a_text_caret_and_leaves_the_field_at_its_end() {
    use crate::protocol::FocusNavigation::*;
    let mut tree = beside_a_button(vec![field()]);
    let _ = tree.focus("field");
    tree.key("Home");
    for caret in 1..=3 {
        assert!(tree.navigate_focus(Right).is_empty());
        assert_eq!(
            (tree.focused.as_deref(), tree.caret_for_test()),
            (Some("field"), caret)
        );
    }
    tree.navigate_focus(Right);
    assert_eq!(
        tree.focused.as_deref(),
        Some("beside"),
        "at the end of its text, Right leaves the field"
    );
}
