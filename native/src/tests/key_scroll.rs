use super::*;
use crate::runtime::tree_key_name;

/// A scroll area 200 px wide and `height` tall over `inside` and then 1000×2000 px of content.
fn area(id: &str, orientation: &str, height: f64, inside: Vec<Node>) -> Node {
    let mut children = inside;
    children.push(node(
        &format!("{id}-content"),
        "view",
        json!({"width":1000,"height":2000,"shrink":0}),
        vec![],
    ));
    let mut area = node(
        id,
        "scroll",
        json!({"width":200,"height":height,"shrink":0}),
        children,
    );
    area.scroll_orientation = orientation.into();
    area
}

fn focusable(mut node: Node) -> Node {
    node.focus_target = true;
    node
}

fn laid_out(children: Vec<Node>) -> Tree {
    let mut tree = Tree::new(root(children));
    tree.compute(240.0, 400.0).unwrap();
    tree
}

/// Runs the frames until every easing scroll has arrived.
fn settle(tree: &mut Tree) {
    let start = tree.motion_time_ms();
    for frame in 1..=120 {
        tree.advance_motion(start + f64::from(frame) * 1000.0 / 60.0);
    }
    assert!(tree.next_motion_tick_ms().is_none(), "the scroll settled");
}

fn press_key(tree: &mut Tree, key: &str) -> Vec<Event> {
    let events = tree.key(key);
    settle(tree);
    events
}

fn offset(tree: &Tree, id: &str) -> f64 {
    tree.entries[id].scroll
}

fn button(id: &str, role: Option<&str>) -> Node {
    let mut button = node(id, "pressable", json!({"width":80,"height":30}), vec![]);
    if let Some(role) = role {
        button.extra_mut().control = Some(serde_json::from_value(json!({"role":role})).unwrap());
    }
    button
}

#[test]
fn the_window_keys_take_the_names_the_tree_scrolls_by() {
    let none = ModifiersState::empty();
    let named = |key: NamedKey, modifiers| tree_key_name(&Key::Named(key), modifiers);
    assert_eq!(named(NamedKey::PageDown, none), Some("PageDown"));
    assert_eq!(named(NamedKey::PageUp, none), Some("PageUp"));
    assert_eq!(named(NamedKey::Space, none), Some("Space"));
    assert_eq!(
        named(NamedKey::Space, ModifiersState::SHIFT),
        Some("ShiftSpace")
    );
    assert_eq!(
        named(NamedKey::PageDown, ModifiersState::SHIFT),
        Some("ShiftPageDown")
    );
    for command in [ModifiersState::CONTROL, ModifiersState::SUPER] {
        assert_eq!(named(NamedKey::Space, command), Some("ModSpace"));
        assert_eq!(named(NamedKey::Home, command), Some("ModHome"));
        assert_eq!(named(NamedKey::End, command), Some("ModEnd"));
        assert_eq!(
            named(NamedKey::End, command | ModifiersState::SHIFT),
            Some("ShiftModEnd")
        );
    }
    assert_eq!(named(NamedKey::Home, none), Some("Home"));
    assert_eq!(
        named(NamedKey::End, ModifiersState::SHIFT),
        Some("ShiftEnd")
    );
    assert_eq!(named(NamedKey::Escape, none), None);
    // A grid's edit key, alone.
    assert_eq!(named(NamedKey::F2, none), Some("F2"));
    assert_eq!(named(NamedKey::F2, ModifiersState::CONTROL), None);
}

#[test]
fn each_scroll_key_moves_a_focused_scroll_area_a_line_a_page_or_to_an_end() {
    let mut tree = laid_out(vec![focusable(area("list", "both", 100.0, vec![]))]);
    assert!(tree.focus("list").is_none());
    assert_eq!(tree.focused.as_deref(), Some("list"));
    let max = tree.entries["list"].scroll_max;
    assert!(max > 1000.0, "the content is taller than the area: {max}");

    press_key(&mut tree, "ArrowDown");
    assert_eq!(offset(&tree, "list"), 40.0, "a line is 40 px");
    press_key(&mut tree, "ArrowUp");
    assert_eq!(offset(&tree, "list"), 0.0);

    press_key(&mut tree, "PageDown");
    let page = offset(&tree, "list");
    assert!(
        page > 60.0 && page < 100.0,
        "a page is the 100 px viewport less a small overlap: {page}"
    );
    press_key(&mut tree, "Space");
    assert_eq!(offset(&tree, "list"), 2.0 * page, "Space goes a page on");
    press_key(&mut tree, "ShiftSpace");
    assert_eq!(offset(&tree, "list"), page, "Shift+Space goes a page back");
    press_key(&mut tree, "PageUp");
    assert_eq!(offset(&tree, "list"), 0.0);

    press_key(&mut tree, "End");
    assert_eq!(offset(&tree, "list"), max);
    press_key(&mut tree, "Home");
    assert_eq!(offset(&tree, "list"), 0.0);
    press_key(&mut tree, "ModEnd");
    assert_eq!(offset(&tree, "list"), max, "Ctrl+End");
    press_key(&mut tree, "ModHome");
    assert_eq!(offset(&tree, "list"), 0.0, "Ctrl+Home");

    let events = tree.key("ArrowRight");
    assert_eq!(
        tree.entries["list"].scroll_x, 40.0,
        "sideways at once, as a wheel's sideways scroll"
    );
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "scroll" && event["id"] == "list")
    );
    tree.key("ArrowLeft");
    assert_eq!(tree.entries["list"].scroll_x, 0.0);
    assert_eq!(
        offset(&tree, "list"),
        0.0,
        "sideways keys leave it vertically"
    );
}

#[test]
fn a_scroll_key_eases_like_a_wheel_notch_and_reports_the_user_scroll() {
    let mut tree = laid_out(vec![focusable(area("list", "vertical", 100.0, vec![]))]);
    tree.focus("list");
    tree.advance_motion(1000.0);
    assert!(tree.key("PageDown").is_empty(), "it scrolls on the frames");
    assert_eq!(offset(&tree, "list"), 0.0, "no jump on the key itself");
    tree.advance_motion(1000.0 + 1000.0 / 60.0);
    let first = offset(&tree, "list");
    assert!(first > 0.0, "the first frame already moves: {first}");
    settle(&mut tree);
    let page = offset(&tree, "list");
    assert!(first < page, "eased over frames: {first} then {page}");
    let scrolls: Vec<_> = tree
        .take_layout_events()
        .into_iter()
        .filter(|event| event["type"] == "scroll")
        .collect();
    assert_eq!(scrolls.last().unwrap()["offset"], page);
    assert!(scrolls.iter().all(|event| event["source"] == "user"));

    // A key while one eases goes on from where that one was headed.
    tree.key("ArrowDown");
    tree.key("ArrowDown");
    settle(&mut tree);
    assert_eq!(offset(&tree, "list"), page + 80.0);
}

#[test]
fn reduced_motion_scrolls_by_key_at_once() {
    let _reduced = crate::environment::reduce_motion_for_test();
    let mut tree = laid_out(vec![focusable(area("list", "vertical", 100.0, vec![]))]);
    tree.focus("list");
    let events = tree.key("ArrowDown");
    assert_eq!(offset(&tree, "list"), 40.0);
    assert!(tree.next_motion_tick_ms().is_none(), "nothing left to ease");
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "scroll" && event["offset"] == 40.0)
    );
    tree.key("End");
    assert_eq!(offset(&tree, "list"), tree.entries["list"].scroll_max);
}

#[test]
fn an_inner_area_at_its_edge_leaves_the_key_to_the_area_around_it() {
    let inner = focusable(area("inner", "vertical", 60.0, vec![]));
    let mut tree = laid_out(vec![area("outer", "vertical", 300.0, vec![inner])]);
    tree.focus("inner");
    let inner_max = tree.entries["inner"].scroll_max;

    press_key(&mut tree, "End");
    assert_eq!(offset(&tree, "inner"), inner_max);
    assert_eq!(
        offset(&tree, "outer"),
        0.0,
        "the inner area moved, not both"
    );
    press_key(&mut tree, "ArrowDown");
    assert_eq!(
        offset(&tree, "outer"),
        40.0,
        "at its end, the next area out scrolls"
    );
    press_key(&mut tree, "ArrowUp");
    assert_eq!(offset(&tree, "inner"), inner_max - 40.0, "back in first");
    assert_eq!(offset(&tree, "outer"), 40.0);

    // A step past the inner edge stops there: no chaining of the rest.
    press_key(&mut tree, "PageDown");
    assert_eq!(offset(&tree, "inner"), inner_max);
    assert_eq!(offset(&tree, "outer"), 40.0);

    press_key(&mut tree, "Home");
    press_key(&mut tree, "Home");
    assert_eq!(offset(&tree, "inner"), 0.0);
    assert_eq!(offset(&tree, "outer"), 0.0);
    tree.key("ArrowUp");
    assert!(
        tree.next_motion_tick_ms().is_none(),
        "both at their start: nothing scrolls"
    );
}

#[test]
fn with_nothing_focused_keys_scroll_the_area_under_the_pointer_or_the_last_focus() {
    let mut tree = laid_out(vec![
        area("top", "vertical", 100.0, vec![]),
        area("bottom", "vertical", 100.0, vec![button("go", None)]),
    ]);
    let bottom = tree.entries["bottom"].rect;
    tree.pointer_move(bottom.x0 + 100.0, bottom.y0 + 50.0);
    press_key(&mut tree, "PageDown");
    assert!(offset(&tree, "bottom") > 0.0, "the area under the pointer");
    assert_eq!(offset(&tree, "top"), 0.0);
    press_key(&mut tree, "Home");

    tree.pointer_leave();
    press_key(&mut tree, "ArrowDown");
    assert_eq!(
        offset(&tree, "bottom"),
        40.0,
        "the area where the pointer left the window"
    );

    let mut tree = laid_out(vec![
        area("top", "vertical", 100.0, vec![]),
        area("bottom", "vertical", 100.0, vec![button("go", None)]),
    ]);
    tree.focus("go");
    tree.blur();
    press_key(&mut tree, "ArrowDown");
    assert_eq!(
        offset(&tree, "bottom"),
        40.0,
        "no pointer: the area around what had focus"
    );
    assert_eq!(offset(&tree, "top"), 0.0);
}

#[test]
fn a_press_inside_a_focusable_scroll_area_focuses_it_for_its_keys() {
    let mut tree = laid_out(vec![focusable(area("list", "vertical", 100.0, vec![]))]);
    let rect = tree.entries["list"].rect;
    tree.pointer_move(rect.x0 + 50.0, rect.y0 + 50.0);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(tree.focused.as_deref(), Some("list"));
    tree.pointer_leave();
    press_key(&mut tree, "ArrowDown");
    assert_eq!(offset(&tree, "list"), 40.0);
}

#[test]
fn a_focused_button_or_link_keeps_its_activation_keys_and_lets_the_rest_scroll() {
    let mut tree = laid_out(vec![area(
        "list",
        "vertical",
        100.0,
        vec![button("go", None), button("docs", Some("link"))],
    )]);
    tree.focus("go");
    for key in ["Space", "Enter"] {
        assert_eq!(
            press_key(&mut tree, key),
            vec![json_event!({"type":"click", "id":"go"})],
            "{key} presses the button"
        );
        assert_eq!(offset(&tree, "list"), 0.0, "{key} does not scroll");
    }
    press_key(&mut tree, "ArrowDown");
    assert_eq!(offset(&tree, "list"), 40.0, "an arrow scrolls around it");
    press_key(&mut tree, "Home");

    tree.focus("docs");
    assert_eq!(
        press_key(&mut tree, "Enter"),
        vec![json_event!({"type":"click", "id":"docs"})]
    );
    assert_eq!(offset(&tree, "list"), 0.0);
    let events = press_key(&mut tree, "Space");
    assert!(
        !events.iter().any(|event| event["type"] == "click"),
        "Space opens no link"
    );
    assert!(offset(&tree, "list") > 40.0, "Space scrolls a page");
    assert_eq!(tree.focused.as_deref(), Some("docs"));
}

#[test]
fn a_focused_text_field_keeps_its_caret_keys() {
    let mut field = node("field", "input", json!({"width":150,"height":30}), vec![]);
    field.extra_mut().value = Some("abc".into());
    let mut tree = laid_out(vec![area("list", "vertical", 100.0, vec![field])]);
    tree.focus("field");
    for key in [
        "Home",
        "ArrowDown",
        "PageDown",
        "Space",
        "ShiftSpace",
        "ModEnd",
    ] {
        press_key(&mut tree, key);
        assert_eq!(offset(&tree, "list"), 0.0, "{key} stays in the field");
    }
    press_key(&mut tree, "Home");
    tree.type_text("x");
    assert_eq!(
        tree.entries["field"].node.extra().value.as_deref(),
        Some("xabc"),
        "Home moved the caret"
    );
}

#[test]
fn a_focused_grid_row_roves_instead_of_scrolling() {
    let rows = (0..3)
        .map(|index| {
            let mut row = node(
                &format!("row-{index}"),
                "pressable",
                json!({"width":80,"height":20}),
                vec![],
            );
            row.extra_mut().control = Some(
                serde_json::from_value(json!({"role":"row","group":"grid","checked":false}))
                    .unwrap(),
            );
            row
        })
        .collect();
    let mut tree = laid_out(vec![area("list", "vertical", 100.0, rows)]);
    tree.focus("row-0");
    press_key(&mut tree, "ArrowDown");
    assert_eq!(tree.focused.as_deref(), Some("row-1"));
    press_key(&mut tree, "End");
    assert_eq!(tree.focused.as_deref(), Some("row-2"));
    assert!(
        press_key(&mut tree, "Space")
            .iter()
            .any(|event| event["type"] == "click" && event["id"] == "row-2")
    );
    assert_eq!(offset(&tree, "list"), 0.0, "the row keys moved no area");
}

#[test]
fn a_focus_target_with_on_key_down_takes_the_scroll_keys() {
    let mut terminal = focusable(node(
        "terminal",
        "surface",
        json!({"width":150,"height":60}),
        vec![],
    ));
    terminal.report_keys = true;
    let mut tree = laid_out(vec![area("list", "vertical", 100.0, vec![terminal])]);
    tree.focus("terminal");
    tree.take_interaction_events();
    for key in ["ArrowDown", "PageDown", "Space", "End"] {
        press_key(&mut tree, key);
        assert_eq!(offset(&tree, "list"), 0.0, "{key} is the app's");
    }
    let keys: Vec<_> = tree
        .take_interaction_events()
        .into_iter()
        .filter(|event| event["type"] == "key")
        .map(|event| event["key"].clone())
        .collect();
    assert_eq!(keys, ["ArrowDown", "PageDown", "Space", "End"]);
}

#[test]
fn keys_stay_inside_an_open_modal() {
    let mut dialog = node(
        "dialog",
        "view",
        json!({"position":"absolute","top":0,"left":0,"width":240,"height":400}),
        vec![button("ok", None)],
    );
    dialog.modal = true;
    let mut tree = laid_out(vec![area("list", "vertical", 100.0, vec![]), dialog]);
    tree.focus("ok");
    press_key(&mut tree, "PageDown");
    tree.blur();
    let rect = tree.entries["list"].rect;
    tree.pointer_move(rect.x0 + 50.0, rect.y0 + 50.0);
    press_key(&mut tree, "PageDown");
    assert_eq!(offset(&tree, "list"), 0.0, "the page behind stays put");
}

/// A 200×100 text area of 200 lines, focused, its caret at the start.
fn text_area() -> Tree {
    let text: String = (0..200).map(|line| format!("line {line}\n")).collect();
    let mut editor = node(
        "editor",
        "textarea",
        json!({"width":200,"height":100}),
        vec![],
    );
    editor.extra_mut().value = Some(text);
    let mut tree = laid_out(vec![area("page", "vertical", 300.0, vec![editor])]);
    tree.focus("editor");
    tree.key("ModHome");
    tree
}

fn caret_line(tree: &Tree) -> usize {
    let value = tree.entries["editor"].node.extra().value.clone().unwrap();
    value[..tree.caret_for_test()].matches('\n').count()
}

#[test]
fn ctrl_home_and_end_go_to_the_start_and_end_of_a_text_area() {
    let mut tree = text_area();
    assert_eq!(offset(&tree, "editor"), 0.0);
    tree.key("ModEnd");
    tree.type_text("Z");
    let value = tree.entries["editor"].node.extra().value.clone().unwrap();
    assert!(value.ends_with("line 199\nZ"), "at the very end");
    assert_eq!(
        offset(&tree, "editor"),
        tree.entries["editor"].scroll_max,
        "the end in view"
    );
    tree.key("ModHome");
    tree.type_text("A");
    let value = tree.entries["editor"].node.extra().value.clone().unwrap();
    assert!(value.starts_with("Aline 0\n"), "at the very start");
    assert_eq!(offset(&tree, "editor"), 0.0);
    settle(&mut tree);
    assert_eq!(offset(&tree, "page"), 0.0, "the page around stays put");
}

#[test]
fn page_down_and_up_move_a_text_areas_caret_a_page_and_scroll_it() {
    let mut tree = text_area();
    tree.key("PageDown");
    let scrolled = offset(&tree, "editor");
    assert!(
        scrolled > 60.0 && scrolled < 100.0,
        "a page of the 100 px area: {scrolled}"
    );
    let line = caret_line(&tree);
    assert!(line >= 3, "the caret went a page of lines down: {line}");

    tree.key("PageUp");
    assert_eq!(offset(&tree, "editor"), 0.0);
    assert_eq!(caret_line(&tree), 0, "and a page back up");

    // From the first line, Page Up goes to the start; from the last, Page Down to the end.
    tree.key("ArrowRight");
    tree.key("PageUp");
    assert_eq!(tree.caret_for_test(), 0);
    for _ in 0..200 {
        tree.key("PageDown");
    }
    let end = tree.entries["editor"]
        .node
        .extra()
        .value
        .as_ref()
        .unwrap()
        .len();
    assert_eq!(tree.caret_for_test(), end);
    assert_eq!(offset(&tree, "editor"), tree.entries["editor"].scroll_max);
    settle(&mut tree);
    assert_eq!(offset(&tree, "page"), 0.0, "the page around stays put");
}

/// A frame of 60 Hz after the last at `now`.
fn frame(tree: &mut Tree, now: &mut f64) {
    *now += 1000.0 / 60.0;
    tree.advance_motion(*now);
}

#[test]
fn a_key_pressed_while_the_inner_area_eases_to_its_edge_stays_with_it() {
    let inner = focusable(area("inner", "vertical", 60.0, vec![]));
    let mut tree = laid_out(vec![area("outer", "vertical", 300.0, vec![inner])]);
    tree.focus("inner");
    let inner_max = tree.entries["inner"].scroll_max;
    let mut now = 1000.0;
    tree.advance_motion(now);
    tree.key("End");
    frame(&mut tree, &mut now);
    let on_the_way = offset(&tree, "inner");
    assert!(on_the_way > 0.0 && on_the_way < inner_max, "{on_the_way}");

    press_key(&mut tree, "ArrowDown");
    assert_eq!(offset(&tree, "inner"), inner_max, "it went on to its end");
    assert_eq!(
        offset(&tree, "outer"),
        0.0,
        "the key was still the inner area's"
    );
    press_key(&mut tree, "ArrowDown");
    assert_eq!(
        offset(&tree, "outer"),
        40.0,
        "pressed at the edge: the area out"
    );
}

#[test]
fn a_held_arrow_takes_the_inner_area_to_its_end_before_the_area_around_it_moves() {
    let inner = focusable(area("inner", "vertical", 60.0, vec![]));
    let mut tree = laid_out(vec![area("outer", "vertical", 300.0, vec![inner])]);
    tree.focus("inner");
    let inner_max = tree.entries["inner"].scroll_max;
    tree.scroll_to_2d("inner", 0.0, inner_max - 100.0);
    let mut now = 1000.0;
    tree.advance_motion(now);
    // A key repeat every other frame.
    for _ in 0..12 {
        tree.key("ArrowDown");
        frame(&mut tree, &mut now);
        frame(&mut tree, &mut now);
        if offset(&tree, "outer") > 0.0 {
            assert_eq!(
                offset(&tree, "inner"),
                inner_max,
                "the area around moves only once the inner one is at its end"
            );
        }
    }
    settle(&mut tree);
    assert_eq!(offset(&tree, "inner"), inner_max);
    assert!(
        offset(&tree, "outer") > 0.0,
        "the last repeats moved the area around"
    );
}

#[test]
fn keys_go_on_scrolling_around_a_focused_node_that_went_away() {
    let mut tree = laid_out(vec![
        area("top", "vertical", 100.0, vec![]),
        area("list", "vertical", 100.0, vec![button("row", None)]),
    ]);
    tree.focus("row");
    tree.mutate(vec![
        TreeMutation::Children {
            id: "list".into(),
            children: vec!["list-content".into()],
        },
        TreeMutation::Remove { id: "row".into() },
    ])
    .unwrap();
    tree.compute(240.0, 400.0).unwrap();
    assert_eq!(tree.focused, None);
    press_key(&mut tree, "PageDown");
    assert!(offset(&tree, "list") > 0.0, "the list it was in scrolls");
    assert_eq!(offset(&tree, "top"), 0.0);

    // As when the whole tree comes again without it.
    let mut tree = laid_out(vec![
        area("top", "vertical", 100.0, vec![]),
        area("list", "vertical", 100.0, vec![button("row", None)]),
    ]);
    tree.focus("row");
    tree.update(root(vec![
        area("top", "vertical", 100.0, vec![]),
        area("list", "vertical", 100.0, vec![]),
    ]));
    tree.compute(240.0, 400.0).unwrap();
    press_key(&mut tree, "PageDown");
    assert!(offset(&tree, "list") > 0.0);
    assert_eq!(offset(&tree, "top"), 0.0);
}

/// A focusable variable virtual list 100 px tall of ten rows estimated at 20 px that lay out at
/// 40 (the last at `last`), showing rows `start..end` (a spacer at the estimate, or the
/// measured heights, for the rest).
fn variable_list(start: usize, end: usize, last: i32) -> Node {
    let rows = (start..end).map(|index| {
        node(
            &format!("r{index}"),
            "row",
            json!({"height":if index == 9 { last } else { 40 },"shrink":0}),
            vec![],
        )
    });
    let before = (start > 0).then(|| {
        // The rows before were measured on the way down, but for the four at the estimate.
        let height = (0..start)
            .map(|index| if index < 3 { 40 } else { 20 })
            .sum::<i32>();
        node("before", "row", json!({"height":height,"shrink":0}), vec![])
    });
    let after = (end < 10).then(|| {
        node(
            "after",
            "row",
            json!({"height":(10 - end) * 20,"shrink":0}),
            vec![],
        )
    });
    let mut list = node(
        "list",
        "scroll",
        json!({"width":200,"height":100,"shrink":0}),
        vec![node(
            "content",
            "column",
            json!({"width":"100%"}),
            before.into_iter().chain(rows).chain(after).collect(),
        )],
    );
    list.focus_target = true;
    list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
    list.extra_mut().virtual_list = Some(
        serde_json::from_value(json!({
            "estimatedItemHeight":20,
            "itemCount":10,
            "windowStart":start,
            "windowEnd":end,
            "renderedKeys":(start..end).map(|index| format!("s:r{index}")).collect::<Vec<_>>()
        }))
        .unwrap(),
    );
    list
}

/// End on the list; the app renders its last rows `frames` frames later.
fn end_of_a_list_rendered_late(frames: usize) {
    let mut tree = laid_out(vec![variable_list(0, 3, 40)]);
    tree.focus("list");
    let estimated = tree.entries["list"].scroll_max;
    let mut now = 1000.0;
    tree.advance_motion(now);
    tree.key("End");
    for _ in 0..frames {
        frame(&mut tree, &mut now);
    }
    if tree.next_motion_tick_ms().is_none() {
        assert_eq!(offset(&tree, "list"), estimated, "at the end as estimated");
    }
    tree.update(root(vec![variable_list(7, 10, 40)]));
    tree.compute(240.0, 400.0).unwrap();
    let max = tree.entries["list"].scroll_max;
    assert!(
        max > estimated,
        "the last rows came taller: {max} > {estimated}"
    );
    for _ in 0..30 {
        frame(&mut tree, &mut now);
        tree.compute(240.0, 400.0).unwrap();
    }
    assert_eq!(offset(&tree, "list"), max, "End reached the last row");
    assert!(tree.next_motion_tick_ms().is_none(), "and stopped there");

    // At the real end, the list no longer follows it.
    tree.update(root(vec![variable_list(7, 10, 80)]));
    tree.compute(240.0, 400.0).unwrap();
    assert!(tree.entries["list"].scroll_max > max);
    assert_eq!(
        offset(&tree, "list"),
        max,
        "a row growing below stays below"
    );
}

#[test]
fn end_follows_a_variable_virtual_list_to_its_last_row() {
    // The rows come in on End's way there, and once it got to the end as estimated.
    end_of_a_list_rendered_late(3);
    end_of_a_list_rendered_late(30);
}

#[test]
fn end_waits_for_a_variable_virtual_lists_last_rows_without_frames() {
    let mut tree = laid_out(vec![variable_list(0, 3, 40)]);
    tree.focus("list");
    press_key(&mut tree, "End");
    assert!(tree.next_motion_tick_ms().is_none());
    tree.compute(240.0, 400.0).unwrap();
    assert!(
        tree.next_motion_tick_ms().is_none(),
        "no frames while the app has yet to render the last rows"
    );
}

#[test]
fn end_follows_a_variable_virtual_list_to_its_last_row_under_reduced_motion() {
    let _reduced = crate::environment::reduce_motion_for_test();
    end_of_a_list_rendered_late(0);
}

#[test]
fn a_slider_steps_a_tenth_of_its_range_on_page_keys_and_leaves_space_to_scrolling() {
    let mut slider = node("volume", "slider", json!({"width":150,"height":20}), vec![]);
    slider.extra_mut().control = Some(
        serde_json::from_value(json!({"role":"slider","value":50,"min":0,"max":200,"step":1}))
            .unwrap(),
    );
    let mut splitter = node(
        "divider",
        "splitter",
        json!({"width":150,"height":6}),
        vec![],
    );
    splitter.extra_mut().control = Some(
        serde_json::from_value(
            json!({"role":"separator","orientation":"vertical","value":50,"min":0,"max":100,"step":5}),
        )
        .unwrap(),
    );
    let mut tree = laid_out(vec![area(
        "list",
        "vertical",
        100.0,
        vec![slider, splitter],
    )]);
    let value = |tree: &Tree, id: &str| {
        tree.entries[id]
            .node
            .extra()
            .control
            .as_ref()
            .unwrap()
            .value
    };
    tree.focus("volume");
    press_key(&mut tree, "PageUp");
    assert_eq!(value(&tree, "volume"), 70.0, "a tenth of the 0–200 range");
    press_key(&mut tree, "PageDown");
    press_key(&mut tree, "PageDown");
    assert_eq!(value(&tree, "volume"), 30.0);
    press_key(&mut tree, "ArrowUp");
    assert_eq!(value(&tree, "volume"), 31.0);
    assert_eq!(
        offset(&tree, "list"),
        0.0,
        "the slider's keys moved no area"
    );
    press_key(&mut tree, "Space");
    let page = offset(&tree, "list");
    assert!(page > 0.0, "Space scrolls a page");
    press_key(&mut tree, "ShiftSpace");
    assert_eq!(offset(&tree, "list"), 0.0, "Shift+Space a page back");
    assert_eq!(value(&tree, "volume"), 31.0);

    tree.focus("divider");
    press_key(&mut tree, "ArrowDown");
    assert_eq!(value(&tree, "divider"), 55.0, "along the splitter");
    assert_eq!(offset(&tree, "list"), 0.0);
    press_key(&mut tree, "PageDown");
    assert_eq!(value(&tree, "divider"), 55.0, "a key the splitter leaves");
    assert_eq!(offset(&tree, "list"), page, "scrolls");
}

/// The list with a scrollToItem request at `offset` (generation 1).
fn requested(mut list: Node, offset: f64) -> Node {
    list.extra_mut()
        .virtual_list
        .as_mut()
        .unwrap()
        .scroll_request =
        Some(serde_json::from_value(json!({"generation":1,"offset":offset})).unwrap());
    list
}

/// End on `list`, then the app's scrollToItem lands before it rendered the last rows, and
/// it renders the rows around where it landed: the list stays there.
fn scroll_to_item_after_end_stays(tree: &mut Tree) {
    tree.update(root(vec![requested(variable_list(0, 3, 40), 40.0)]));
    tree.compute(240.0, 400.0).unwrap();
    let landed = offset(tree, "list");
    tree.update(root(vec![requested(variable_list(0, 4, 40), 40.0)]));
    tree.compute(240.0, 400.0).unwrap();
    assert_eq!(
        offset(tree, "list"),
        landed,
        "scrollToItem stays where it landed"
    );
}

#[test]
fn a_scroll_to_item_ends_the_end_keys_trip_under_reduced_motion() {
    let _reduced = crate::environment::reduce_motion_for_test();
    let mut tree = laid_out(vec![variable_list(0, 3, 40)]);
    tree.focus("list");
    tree.key("End");
    scroll_to_item_after_end_stays(&mut tree);
}

#[test]
fn a_scroll_to_item_ends_the_end_keys_trip_once_it_arrived() {
    let mut tree = laid_out(vec![variable_list(0, 3, 40)]);
    tree.focus("list");
    let mut now = 1000.0;
    tree.advance_motion(now);
    tree.key("End");
    for _ in 0..30 {
        frame(&mut tree, &mut now);
    }
    assert!(tree.next_motion_tick_ms().is_none());
    scroll_to_item_after_end_stays(&mut tree);
}

#[test]
fn keys_stay_with_a_focused_node_that_went_away_wherever_the_pointer_is() {
    let mut tree = laid_out(vec![
        area("top", "vertical", 100.0, vec![]),
        area("list", "vertical", 100.0, vec![button("row", None)]),
    ]);
    tree.pointer_move(20.0, 20.0);
    tree.focus("row");
    press_key(&mut tree, "PageDown");
    let first = offset(&tree, "list");
    assert!(first > 0.0, "the focused row's list scrolls");
    tree.mutate(vec![
        TreeMutation::Children {
            id: "list".into(),
            children: vec!["list-content".into()],
        },
        TreeMutation::Remove { id: "row".into() },
    ])
    .unwrap();
    tree.compute(240.0, 400.0).unwrap();
    assert_eq!(tree.focused, None);
    press_key(&mut tree, "PageDown");
    assert!(
        offset(&tree, "list") > first,
        "the list it was in goes on scrolling"
    );
    assert_eq!(offset(&tree, "top"), 0.0, "not the area under the pointer");

    // A press elsewhere ends that: keys follow the pointer again.
    let rect = tree.entries["top"].rect;
    tree.pointer_move(rect.x0 + 4.0, rect.y0 + 4.0);
    tree.pointer_down();
    tree.pointer_up();
    let list = offset(&tree, "list");
    press_key(&mut tree, "PageDown");
    assert_eq!(offset(&tree, "list"), list);
}
