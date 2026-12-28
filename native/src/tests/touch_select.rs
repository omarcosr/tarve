use super::*;
use crate::tree::{EditAction, PointerDevice};
use serde_json::Value;

fn finger() -> PointerDevice {
    PointerDevice::of_type(Some("touch"))
}

/// A 640×480 window holding an Input ("field") 240 px wide with `value`, selectable text
/// ("words") and a pressable ("pad") below them.
fn page(value: &str) -> Tree {
    let mut input = node(
        "field",
        "input",
        json!({"width":240,"height":40,"fontSize":14,"userSelect":"text"}),
        vec![],
    );
    input.extra_mut().value = Some(value.into());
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

/// Where the character at byte `index` of the field's value is drawn: the middle of its box.
fn character_at(tree: &mut Tree, index: usize) -> (f64, f64) {
    tree.place_caret_for_test("field", index);
    let before = tree.ime_cursor_area().unwrap();
    tree.place_caret_for_test("field", index + 1);
    let after = tree.ime_cursor_area().unwrap();
    tree.focused = None;
    ((before.x0 + after.x0) / 2.0, before.center().y)
}

/// A tap of its own: a tap right after another press is no double tap.
fn tap(tree: &mut Tree, (x, y): (f64, f64)) -> Vec<Event> {
    tree.set_pointer_device(finger());
    tree.pointer_move(x, y);
    tree.script_click_count(1);
    let mut events = tree.pointer_down();
    events.extend(tree.pointer_up());
    events
}

fn long_press(tree: &mut Tree, (x, y): (f64, f64)) -> Vec<Event> {
    tree.set_pointer_device(finger());
    tree.pointer_move(x, y);
    tree.touch_long_press();
    let mut events = tree.pointer_down();
    events.extend(tree.pointer_up());
    events
}

/// The handles shown, by name.
fn handles(tree: &mut Tree) -> Vec<String> {
    let snapshot = tree.touch_selection_snapshot_json();
    snapshot["handles"]
        .as_array()
        .map(|handles| {
            handles
                .iter()
                .map(|handle| handle["handle"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The middle of the handle `name`.
fn handle(tree: &mut Tree, name: &str) -> (f64, f64) {
    let snapshot = tree.touch_selection_snapshot_json();
    let handle = snapshot["handles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|handle| handle["handle"] == name)
        .unwrap_or_else(|| panic!("no {name} handle: {snapshot}"))
        .clone();
    let number = |key: &str| handle[key].as_f64().unwrap();
    (
        number("x") + number("width") / 2.0,
        number("y") + number("height") / 2.0,
    )
}

/// The toolbar's items by action, or None while it does not show.
fn toolbar(tree: &mut Tree) -> Option<Vec<String>> {
    let snapshot = tree.touch_selection_snapshot_json();
    let items = snapshot["toolbar"]["items"].as_array()?;
    Some(
        items
            .iter()
            .map(|item| item["action"].as_str().unwrap().to_string())
            .collect(),
    )
}

/// The middle of the toolbar's `action` item.
fn toolbar_item(tree: &mut Tree, action: &str) -> (f64, f64) {
    let snapshot = tree.touch_selection_snapshot_json();
    let item = snapshot["toolbar"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["action"] == action)
        .unwrap()
        .clone();
    let number = |key: &str| item[key].as_f64().unwrap();
    (
        number("x") + number("width") / 2.0,
        number("y") + number("height") / 2.0,
    )
}

#[test]
fn a_long_press_on_a_word_in_a_field_selects_it_with_two_handles_and_the_toolbar() {
    let mut tree = page("hello world");
    let o = character_at(&mut tree, 7);
    let h = character_at(&mut tree, 0);
    long_press(&mut tree, o);
    assert_eq!(tree.focused.as_deref(), Some("field"));
    assert_eq!(tree.selected_text().as_deref(), Some("world"));
    assert_eq!(handles(&mut tree), ["start", "end"]);
    // The clipboard holds no text: no Paste.
    assert_eq!(
        toolbar(&mut tree),
        Some(vec!["cut".into(), "copy".into(), "selectAll".into()])
    );
    assert!(tree.take_touch_haptic(), "the long press plays its haptic");
    assert!(!tree.take_touch_haptic(), "once");

    // A finger's tap places the caret, with one handle and no toolbar.
    tap(&mut tree, h);
    assert_eq!(tree.selected_text(), None);
    assert_eq!(handles(&mut tree), ["caret"]);
    assert_eq!(toolbar(&mut tree), None);
    assert!(!tree.take_touch_haptic(), "a tap plays none");
}

#[test]
fn a_tap_on_the_caret_handle_shows_and_hides_the_toolbar() {
    let mut tree = page("hello world");
    let w = character_at(&mut tree, 6);
    tap(&mut tree, w);
    let caret = handle(&mut tree, "caret");
    tap(&mut tree, caret);
    assert_eq!(
        tree.focused.as_deref(),
        Some("field"),
        "the handle takes no focus"
    );
    assert_eq!(toolbar(&mut tree), Some(vec!["selectAll".into()]));
    tap(&mut tree, caret);
    assert_eq!(toolbar(&mut tree), None);
    assert_eq!(handles(&mut tree), ["caret"]);
}

#[test]
fn dragging_a_handle_moves_its_end_and_past_the_fields_edge_scrolls_it_on() {
    let mut tree = page("alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu");
    let a = character_at(&mut tree, 1);
    long_press(&mut tree, a);
    assert_eq!(tree.selected_text().as_deref(), Some("alpha"));
    let field = tree.entries["field"].rect;

    // The end handle dragged past the field's right edge: the selection reaches past the
    // text in view, the toolbar waits for the finger to lift.
    let end = handle(&mut tree, "end");
    tree.pointer_move(end.0, end.1);
    assert!(tree.pointer_down().is_empty(), "the handle takes the press");
    tree.pointer_move(field.x1 + 30.0, end.1);
    assert_eq!(toolbar(&mut tree), None, "no toolbar while a handle drags");
    let reached = tree.selected_text().unwrap();
    assert!(reached.starts_with("alpha beta"), "{reached}");
    let scrolled = tree.input_scroll_x("field");
    assert!(scrolled > 0.0, "the field follows the dragged end");
    // Held there, the field keeps scrolling, a step a frame, until the text ends.
    assert!(tree.next_motion_tick_ms().is_some(), "frames come");
    let mut now = tree.motion_time_ms();
    for _ in 0..240 {
        now += 16.0;
        tree.advance_motion(now);
    }
    assert!(tree.input_scroll_x("field") > scrolled);
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu")
    );
    assert!(
        tree.next_motion_tick_ms().is_none(),
        "no more frames once the text ends"
    );
    tree.pointer_up();
    assert!(
        toolbar(&mut tree).is_some(),
        "the toolbar is back after the drag"
    );
}

#[test]
fn a_press_that_focuses_an_overflowing_field_lands_where_its_text_showed() {
    // Focus puts the caret at the end, which the field scrolls to once focused: the press hits
    // the text as the blurred field showed it, from its start.
    let mut tree = page("alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu");
    let l = character_at(&mut tree, 1);
    tree.set_pointer_device(PointerDevice::MOUSE);
    tree.pointer_move(l.0, l.1);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(tree.focused.as_deref(), Some("field"));
    assert!(
        (1..=2).contains(&tree.caret_for_test()),
        "{}",
        tree.caret_for_test()
    );
    assert_eq!(tree.input_scroll_x("field"), 0.0);
}

#[test]
fn a_dragged_handle_never_collapses_the_selection() {
    let mut tree = page("hello world");
    let o = character_at(&mut tree, 7);
    long_press(&mut tree, o);
    let start = handle(&mut tree, "start");
    tree.pointer_move(start.0, start.1);
    tree.pointer_down();
    // The text ends where the selection does: the start handle would meet the end there.
    tree.pointer_move(start.0 + 400.0, start.1);
    tree.pointer_up();
    assert_eq!(tree.selected_text().as_deref(), Some("world"));
    assert_eq!(handles(&mut tree), ["start", "end"]);
}

#[test]
fn the_toolbar_hides_while_a_finger_scrolls_and_the_handles_follow_the_text() {
    let words: Node = serde_json::from_value(json!({
        "id":"words", "kind":"text", "text":"Selectable words in a list",
        "style":{"fontSize":14,"userSelect":"text","width":300,"shrink":0}, "children":[]
    }))
    .unwrap();
    let above = node("above", "view", json!({"height":100,"shrink":0}), vec![]);
    let below = node("below", "view", json!({"height":600,"shrink":0}), vec![]);
    let list = node(
        "list",
        "scroll",
        json!({"width":320,"height":240,"shrink":0}),
        vec![above, words, below],
    );
    let mut tree = Tree::new(root(vec![list]));
    tree.compute(640.0, 480.0).unwrap();
    let words = tree.visible_rect("words").unwrap();
    long_press(&mut tree, (words.x0 + 2.0, words.center().y));
    assert_eq!(tree.selected_text().as_deref(), Some("Selectable"));
    assert_eq!(handles(&mut tree), ["start", "end"]);
    assert_eq!(
        toolbar(&mut tree),
        Some(vec!["copy".into(), "selectAll".into()])
    );
    let (_, y) = handle(&mut tree, "start");

    tree.wheel_pixels(0.0, 30.0, false, None);
    tree.compute(640.0, 480.0).unwrap();
    let scrolled = tree.entries["list"].scroll;
    assert!(scrolled > 0.0);
    assert_eq!(toolbar(&mut tree), None, "hidden while the finger scrolls");
    let moved = handle(&mut tree, "start").1;
    assert!(
        (moved - (y - scrolled)).abs() < 1e-6,
        "the handle moves with the text: {y} to {moved} by {scrolled}"
    );
    tree.wheel_pixels(0.0, 0.0, true, None);
    assert!(toolbar(&mut tree).is_some(), "back once the scroll ends");

    // Scrolled out of view, the handles and the toolbar hide.
    tree.wheel_pixels(0.0, 200.0, true, None);
    tree.compute(640.0, 480.0).unwrap();
    assert!(handles(&mut tree).is_empty());
    assert_eq!(toolbar(&mut tree), None);
}

#[test]
fn blur_typing_and_a_mouse_or_pen_end_the_touch_ui() {
    let mut tree = page("hello world");
    let o = character_at(&mut tree, 7);
    long_press(&mut tree, o);
    tree.type_text("x");
    assert_eq!(tree.touch_selection_snapshot_json(), Value::Null, "typing");

    long_press(&mut tree, o);
    tree.set_pointer_device(PointerDevice::MOUSE);
    tree.pointer_move(o.0 + 1.0, o.1);
    assert_eq!(
        tree.touch_selection_snapshot_json(),
        Value::Null,
        "a mouse move"
    );

    long_press(&mut tree, o);
    tree.set_pointer_device(PointerDevice::of_type(Some("pen")));
    tree.pointer_move(o.0, o.1);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(
        tree.touch_selection_snapshot_json(),
        Value::Null,
        "a pen press"
    );

    long_press(&mut tree, o);
    tree.blur();
    assert_eq!(tree.touch_selection_snapshot_json(), Value::Null, "blur");

    long_press(&mut tree, o);
    tap(&mut tree, (600.0, 400.0));
    assert_eq!(
        tree.touch_selection_snapshot_json(),
        Value::Null,
        "a tap away"
    );
}

#[test]
fn a_mouse_or_pen_press_on_text_makes_no_touch_ui() {
    let mut tree = page("hello world");
    let o = character_at(&mut tree, 7);
    for device in [PointerDevice::MOUSE, PointerDevice::of_type(Some("pen"))] {
        tree.set_pointer_device(device);
        tree.pointer_move(o.0, o.1);
        tree.touch_long_press();
        tree.pointer_down();
        tree.pointer_up();
        assert_eq!(tree.touch_selection_snapshot_json(), Value::Null);
        assert!(!tree.take_touch_haptic());
    }
}

#[test]
fn the_toolbar_runs_the_edit_menus_select_all_cut_copy_and_paste() {
    let mut tree = page("hello world");
    let o = character_at(&mut tree, 7);
    long_press(&mut tree, o);
    let select_all = toolbar_item(&mut tree, "selectAll");
    tap(&mut tree, select_all);
    assert_eq!(tree.selected_text().as_deref(), Some("hello world"));
    assert_eq!(
        handles(&mut tree),
        ["start", "end"],
        "the handles stay, on everything"
    );
    assert_eq!(
        toolbar(&mut tree),
        Some(vec!["cut".into(), "copy".into()]),
        "nothing more to select"
    );
    assert_eq!(tree.take_edit_action(), None, "Select All ran in the tree");

    let copy = toolbar_item(&mut tree, "copy");
    tap(&mut tree, copy);
    assert_eq!(
        tree.take_edit_action(),
        Some(EditAction::Copy),
        "Copy waits for the host's clipboard"
    );
    assert_eq!(tree.touch_selection_snapshot_json(), Value::Null);

    // With text on the clipboard, a long press on an empty field offers Paste.
    let mut empty = page("");
    empty.set_clipboard_probe(|| true);
    let field = empty.entries["field"].rect;
    long_press(&mut empty, (field.x0 + 20.0, field.center().y));
    assert_eq!(handles(&mut empty), ["caret"]);
    assert_eq!(toolbar(&mut empty), Some(vec!["paste".into()]));
    let paste = toolbar_item(&mut empty, "paste");
    tap(&mut empty, paste);
    assert_eq!(empty.take_edit_action(), Some(EditAction::Paste));
}

#[test]
fn selectable_text_takes_a_long_press_word_and_its_handles_move_the_selection() {
    let mut tree = page("");
    let words = tree.entries["words"].rect;
    long_press(&mut tree, (words.x0 + 2.0, words.center().y));
    assert_eq!(tree.selected_text().as_deref(), Some("Selectable"));
    assert_eq!(
        toolbar(&mut tree),
        Some(vec!["copy".into(), "selectAll".into()])
    );
    let end = handle(&mut tree, "end");
    tree.pointer_move(end.0, end.1);
    tree.pointer_down();
    tree.pointer_move(words.x1 - 2.0, end.1);
    tree.pointer_up();
    assert_eq!(tree.selected_text().as_deref(), Some("Selectable words"));
}

#[test]
fn a_finger_on_a_handle_drags_it_instead_of_scrolling_or_reaching_a_control() {
    let mut tree = page("hello world");
    let o = character_at(&mut tree, 7);
    long_press(&mut tree, o);
    let end = handle(&mut tree, "end");
    tree.place_pointer(end.0, end.1);
    assert_eq!(tree.drag_axes_at_pointer(), (true, true));
    assert_eq!(tree.touch_target(end.0, end.1, 12.0), end);
}

#[test]
fn a_long_press_the_edit_menu_took_leaves_the_next_press_a_single_one() {
    let mut tree = page("hello world");
    let w = character_at(&mut tree, 6);
    for device in [PointerDevice::MOUSE, finger()] {
        tree.set_pointer_device(PointerDevice::MOUSE);
        tree.pointer_move(w.0, w.1);
        tree.pointer_button(2, true);
        tree.pointer_context();
        tree.pointer_button(2, false);
        assert!(tree.edit_menu_open());
        // The finger's press only closes the menu.
        long_press(&mut tree, (600.0, 400.0));
        assert!(!tree.edit_menu_open());

        tree.set_pointer_device(device);
        tree.pointer_move(w.0, w.1);
        tree.script_click_count(1);
        tree.pointer_down();
        tree.pointer_up();
        assert_eq!(tree.selected_text(), None, "{device:?} places the caret");
        assert!(!tree.take_touch_haptic(), "{device:?}");
    }
    assert_eq!(handles(&mut tree), ["caret"]);
    assert_eq!(toolbar(&mut tree), None);
}

#[test]
fn the_touch_ui_of_selected_text_goes_once_the_text_is_disabled_or_hidden() {
    let document = |disabled: bool, display: &str, portal: bool| {
        let words: Node = serde_json::from_value(json!({
            "id":"words", "kind":"text", "text":"Selectable words",
            "style":{"fontSize":14,"userSelect":"text","width":300,"display":display},
            "children":[]
        }))
        .unwrap();
        let mut layer = node("layer", "column", json!({"width":300}), vec![words]);
        layer.portal = portal;
        let mut holder = node("holder", "column", json!({"width":300}), vec![layer]);
        holder.disabled = disabled;
        root(vec![holder])
    };
    for portal in [false, true] {
        for (disabled, display) in [(true, "flex"), (false, "none")] {
            let case = format!("portal {portal} disabled {disabled} display {display}");
            let mut tree = Tree::new(document(false, "flex", portal));
            tree.compute(640.0, 480.0).unwrap();
            let words = tree.entries["words"].rect;
            long_press(&mut tree, (words.x0 + 2.0, words.center().y));
            assert_eq!(handles(&mut tree), ["start", "end"], "{case}");
            tree.update(document(disabled, display, portal));
            tree.compute(640.0, 480.0).unwrap();
            assert_eq!(tree.touch_selection_snapshot_json(), Value::Null, "{case}");
        }
    }
}

#[test]
fn the_touch_ui_follows_the_text_its_handles_moved_the_selection_into() {
    #[derive(Clone, Copy, PartialEq)]
    enum Change {
        None,
        DisableFirst,
        DisableSecond,
        HideSecond,
        Modal,
    }
    let document = |change: Change| {
        let text = |id: &str, words: &str, display: &str| -> Node {
            serde_json::from_value(json!({
                "id":id, "kind":"text", "text":words,
                "style":{"fontSize":14,"userSelect":"text","width":300,"display":display},
                "children":[]
            }))
            .unwrap()
        };
        let hidden = if change == Change::HideSecond {
            "none"
        } else {
            "flex"
        };
        let mut first = node(
            "first",
            "column",
            json!({"width":300}),
            vec![text("a", "Alpha one", "flex")],
        );
        first.disabled = change == Change::DisableFirst;
        let mut second = node(
            "second",
            "column",
            json!({"width":300}),
            vec![text("b", "Bravo two", hidden)],
        );
        second.disabled = change == Change::DisableSecond;
        let mut children = vec![first, second];
        if change == Change::Modal {
            let mut dialog = node("dialog", "column", json!({"width":100,"height":40}), vec![]);
            dialog.portal = true;
            dialog.modal = true;
            children.push(dialog);
        }
        root(children)
    };
    for (change, kept) in [
        (Change::None, true),
        (Change::DisableFirst, true),
        (Change::DisableSecond, false),
        (Change::HideSecond, false),
        (Change::Modal, false),
    ] {
        let mut tree = Tree::new(document(Change::None));
        tree.compute(640.0, 480.0).unwrap();
        let a = tree.entries["a"].rect;
        let b = tree.entries["b"].rect;
        long_press(&mut tree, (a.x0 + 2.0, a.center().y));
        // Both handles into the second text, a line down: the selection no longer touches the
        // first. A handle hangs below its line, so the finger moves by the lines' distance.
        let down = b.center().y - a.center().y;
        for (name, x) in [("end", b.x1 - 2.0), ("start", b.x0 + 1.0)] {
            let at = handle(&mut tree, name);
            tree.pointer_move(at.0, at.1);
            tree.pointer_down();
            tree.pointer_move(x, at.1 + down);
            tree.pointer_up();
        }
        let selected = tree.selected_text().unwrap_or_default();
        assert!(
            selected.ends_with("two") && !selected.contains("one"),
            "only the second text is selected: {selected:?}"
        );
        tree.update(document(change));
        tree.compute(640.0, 480.0).unwrap();
        let shown = tree.touch_selection_snapshot_json() != Value::Null;
        assert_eq!(shown, kept, "change {}", change as u8);
    }
}

#[test]
fn a_select_all_selection_whose_end_text_goes_still_opens_its_menu_from_the_keyboard() {
    let document = |with_b: bool| {
        let text = |id: &str, words: &str| -> Node {
            serde_json::from_value(json!({
                "id":id, "kind":"text", "text":words, "style":{"fontSize":14,"width":300}, "children":[]
            }))
            .unwrap()
        };
        let mut texts = vec![text("c", "Charlie three")];
        if with_b {
            texts.insert(0, text("b", "Bravo two"));
        }
        root(vec![node(
            "block",
            "column",
            json!({"width":300,"userSelect":"all"}),
            texts,
        )])
    };
    let mut tree = Tree::new(document(true));
    tree.compute(640.0, 480.0).unwrap();
    let b = tree.entries["b"].rect;
    tree.pointer_move(b.center().x, b.center().y);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("Bravo two\nCharlie three")
    );
    tree.update(document(false));
    tree.compute(640.0, 480.0).unwrap();
    assert_eq!(tree.selected_text().as_deref(), Some("Charlie three"));
    let events = tree.key("ContextMenu");
    assert!(
        events.iter().any(|event| event["type"] == "context"),
        "the Menu key opens the selection's menu: {events:?}"
    );
}

#[test]
fn a_selection_dragged_into_a_select_all_subtree_keeps_its_touch_ui_while_that_subtree_shows() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Change {
        None,
        DisableFirst,
        HideA,
        InertFirst,
        UnselectableA,
        RemoveFirst,
        DisableSecond,
    }
    let document = |change: Change| {
        // The second text takes `userSelect: all` from its column.
        let text = |id: &str, words: &str, style: Value| -> Node {
            serde_json::from_value(json!({
                "id":id, "kind":"text", "text":words, "style":style, "children":[]
            }))
            .unwrap()
        };
        let selectable = match change {
            Change::HideA => {
                json!({"fontSize":14,"userSelect":"text","width":300,"display":"none"})
            }
            Change::UnselectableA => json!({"fontSize":14,"userSelect":"none","width":300}),
            _ => json!({"fontSize":14,"userSelect":"text","width":300}),
        };
        let inherited = json!({"fontSize":14,"width":300});
        let mut first = node(
            "first",
            "column",
            json!({"width":300,"height":240}),
            vec![text("a", "Alpha one", selectable)],
        );
        first.disabled = change == Change::DisableFirst;
        first.inert = change == Change::InertFirst;
        let mut second = node(
            "second",
            "column",
            json!({"width":300,"userSelect":"all"}),
            vec![text("b", "Bravo two", inherited)],
        );
        second.disabled = change == Change::DisableSecond;
        if change == Change::RemoveFirst {
            root(vec![second])
        } else {
            root(vec![first, second])
        }
    };
    for (change, kept) in [
        (Change::DisableFirst, true),
        (Change::HideA, true),
        (Change::InertFirst, true),
        (Change::UnselectableA, true),
        (Change::RemoveFirst, true),
        (Change::DisableSecond, false),
    ] {
        let mut tree = Tree::new(document(Change::None));
        tree.compute(640.0, 480.0).unwrap();
        let a = tree.entries["a"].rect;
        let b = tree.entries["b"].rect;
        long_press(&mut tree, (a.x0 + 2.0, a.center().y));
        let end = handle(&mut tree, "end");
        tree.pointer_move(end.0, end.1);
        tree.pointer_down();
        tree.pointer_move(b.center().x, end.1 + (b.center().y - a.center().y));
        tree.pointer_up();
        assert_eq!(tree.selected_text().as_deref(), Some("Bravo two"));
        tree.update(document(change));
        tree.compute(640.0, 480.0).unwrap();
        assert_eq!(toolbar(&mut tree).is_some(), kept, "{change:?}");
        if kept {
            assert_eq!(
                tree.selected_text().as_deref(),
                Some("Bravo two"),
                "{change:?}"
            );
            let b = tree.entries["b"].rect;
            let (_, y) = toolbar_item(&mut tree, "copy");
            assert!(
                (b.y0 - 80.0..=b.y1 + 80.0).contains(&y),
                "{change:?}: the toolbar at {y} hangs by the selected block at {}..{}",
                b.y0,
                b.y1
            );
        }
    }
}
