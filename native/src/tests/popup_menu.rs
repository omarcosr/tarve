use super::*;
use crate::menu::{self, MenuCommand};
use crate::protocol::TrayMenuItem;
use crate::tree::EditAction;
use serde_json::Value;

fn item(id: &str) -> TrayMenuItem {
    TrayMenuItem {
        id: Some(id.into()),
        label: Some(format!("&{id}")),
        ..Default::default()
    }
}

fn separator() -> TrayMenuItem {
    TrayMenuItem {
        separator: true,
        ..Default::default()
    }
}

/// open, a separator, more ▸ (a, b), off (disabled), quit.
fn items() -> Vec<TrayMenuItem> {
    let mut off = item("off");
    off.disabled = true;
    vec![
        item("open"),
        separator(),
        TrayMenuItem {
            label: Some("More".into()),
            items: vec![item("a"), item("b")],
            ..Default::default()
        },
        off,
        item("quit"),
    ]
}

/// A 640×480 window with a field ("field", "hello world") and a pressable ("pad").
fn page() -> Tree {
    let mut field = node("field", "input", json!({"width":240,"height":40}), vec![]);
    field.extra_mut().value = Some("hello world".into());
    let pad = node("pad", "pressable", json!({"width":100,"height":40}), vec![]);
    let mut tree = Tree::new(root(vec![field, pad]));
    tree.compute(640.0, 480.0).unwrap();
    tree
}

fn open(tree: &mut Tree, menu: &[TrayMenuItem], at: Option<(f64, f64)>) {
    let items = menu::expand(menu).unwrap();
    let commands = menu::commands(&items);
    tree.open_popup_menu("r1".into(), items, commands, at)
        .unwrap();
}

/// Level `level`'s box: x, y, width, height.
fn frame(tree: &mut Tree, level: usize) -> (f64, f64, f64, f64) {
    let level = tree.popup_menu_snapshot_json()["levels"][level].clone();
    let at = |key: &str| level[key].as_f64().unwrap();
    (at("x"), at("y"), at("width"), at("height"))
}

fn levels(tree: &mut Tree) -> usize {
    tree.popup_menu_snapshot_json()["levels"]
        .as_array()
        .map_or(0, Vec::len)
}

/// The centre of item `index` of open level `level`.
fn centre(tree: &mut Tree, level: usize, index: usize) -> (f64, f64) {
    let item = tree.popup_menu_snapshot_json()["levels"][level]["items"][index].clone();
    let at = |key: &str| item[key].as_f64().unwrap();
    (at("x") + at("width") / 2.0, at("y") + at("height") / 2.0)
}

fn click(tree: &mut Tree, (x, y): (f64, f64)) -> Vec<Event> {
    tree.pointer_move(x, y);
    let mut events = tree.pointer_down();
    events.extend(tree.pointer_up());
    events.extend(tree.take_interaction_events());
    events
}

fn highlighted(tree: &mut Tree, level: usize) -> Option<String> {
    let snapshot = tree.popup_menu_snapshot_json();
    snapshot["levels"][level]["items"]
        .as_array()?
        .iter()
        .find(|item| item["highlighted"] == true)
        .and_then(|item| item["id"].as_str().map(String::from))
}

#[test]
fn a_drawn_popup_menu_opens_where_asked_and_a_click_chooses_an_item() {
    let mut tree = page();
    open(&mut tree, &items(), Some((50.0, 60.0)));
    let snapshot = tree.popup_menu_snapshot_json();
    let level = &snapshot["levels"][0];
    assert_eq!(
        (level["x"].as_f64(), level["y"].as_f64()),
        (Some(50.0), Some(60.0))
    );
    let labels: Vec<Value> = level["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].clone())
        .collect();
    assert_eq!(
        labels,
        [
            json!("open"),
            Value::Null,
            json!("More"),
            json!("off"),
            json!("quit")
        ]
    );
    assert_eq!(level["items"][3]["enabled"], false);
    assert_eq!(level["items"][2]["submenu"], true);

    let quit = centre(&mut tree, 0, 4);
    let events = click(&mut tree, quit);
    assert!(
        !events.iter().any(|event| event.kind() == "click"),
        "the page under the menu gets no click"
    );
    assert!(!tree.popup_menu_open(), "choosing closes the menu");
    assert_eq!(
        tree.take_popup_choices(),
        [("r1".into(), Some(MenuCommand::Item("quit".into())))]
    );
    assert!(tree.take_popup_choices().is_empty(), "taken once");
}

#[test]
fn hovering_a_submenu_opens_it_and_a_disabled_item_does_nothing() {
    let mut tree = page();
    open(&mut tree, &items(), Some((20.0, 20.0)));
    let off = centre(&mut tree, 0, 3);
    click(&mut tree, off);
    assert!(
        tree.popup_menu_open(),
        "a disabled item keeps the menu open"
    );
    let more = centre(&mut tree, 0, 2);
    tree.pointer_move(more.0, more.1);
    let levels = tree.popup_menu_snapshot_json()["levels"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(levels, 2, "the submenu opened beside its row");
    let sub = &tree.popup_menu_snapshot_json()["levels"][1];
    assert!(
        sub["x"].as_f64().unwrap()
            >= tree.popup_menu_snapshot_json()["levels"][0]["x"]
                .as_f64()
                .unwrap()
                + 100.0,
        "beside the menu, not over it"
    );
    let b = centre(&mut tree, 1, 1);
    click(&mut tree, b);
    assert_eq!(
        tree.take_popup_choices(),
        [("r1".into(), Some(MenuCommand::Item("b".into())))]
    );
}

#[test]
fn the_keyboard_moves_through_the_menu_and_its_submenus() {
    let mut tree = page();
    open(&mut tree, &items(), None);
    tree.key("ArrowDown");
    assert_eq!(highlighted(&mut tree, 0).as_deref(), Some("open"));
    tree.key("ArrowUp");
    assert_eq!(
        highlighted(&mut tree, 0).as_deref(),
        Some("quit"),
        "it wraps"
    );
    tree.key("ArrowUp");
    assert_eq!(
        tree.popup_menu_snapshot_json()["levels"][0]["items"][2]["highlighted"],
        true,
        "the disabled item and the separator are skipped"
    );
    tree.key("ArrowRight");
    assert_eq!(
        highlighted(&mut tree, 1).as_deref(),
        Some("a"),
        "the submenu opens at its first item"
    );
    tree.key("ArrowLeft");
    assert_eq!(
        tree.popup_menu_snapshot_json()["levels"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    tree.key("Enter");
    tree.key("ArrowDown");
    assert_eq!(highlighted(&mut tree, 1).as_deref(), Some("b"));
    assert!(tree.type_text("x").is_empty(), "typing goes to the menu");
    tree.key("Enter");
    assert_eq!(
        tree.take_popup_choices(),
        [("r1".into(), Some(MenuCommand::Item("b".into())))]
    );
}

#[test]
fn navigate_focus_goes_to_the_open_menu_before_the_page() {
    use crate::protocol::FocusNavigation::*;
    let mut tree = page();
    let _ = tree.focus("field");
    open(&mut tree, &items(), None);
    tree.navigate_focus(Down);
    assert_eq!(highlighted(&mut tree, 0).as_deref(), Some("open"));
    assert_eq!(
        tree.focused.as_deref(),
        Some("field"),
        "focus stays behind the menu"
    );
    tree.navigate_focus(Activate);
    assert_eq!(
        tree.take_popup_choices(),
        [("r1".into(), Some(MenuCommand::Item("open".into())))]
    );
    open(&mut tree, &items(), None);
    tree.navigate_focus(Cancel);
    assert!(!tree.popup_menu_open());
    assert_eq!(tree.take_popup_choices(), [("r1".into(), None)]);
    tree.navigate_focus(Down);
    assert_eq!(
        tree.focused.as_deref(),
        Some("pad"),
        "with the menu closed, Down leaves the one-line field"
    );
}

#[test]
fn escape_or_a_press_outside_closes_it_with_nothing_chosen() {
    let mut tree = page();
    open(&mut tree, &items(), Some((300.0, 300.0)));
    tree.key("ArrowUp");
    tree.key("ArrowUp");
    tree.key("ArrowRight");
    assert!(tree.escape().is_empty());
    assert!(tree.popup_menu_open(), "Escape closes the submenu first");
    tree.escape();
    assert!(!tree.popup_menu_open());
    assert_eq!(tree.take_popup_choices(), [("r1".into(), None)]);

    open(&mut tree, &items(), Some((300.0, 300.0)));
    let pad = tree.entries["pad"].rect;
    let events = click(&mut tree, (pad.x0 + 5.0, pad.y0 + 5.0));
    assert!(!tree.popup_menu_open());
    assert!(
        !events.iter().any(|event| event.kind() == "click"),
        "the press that closed the menu is the menu's"
    );
    assert_eq!(tree.take_popup_choices(), [("r1".into(), None)]);

    open(&mut tree, &items(), Some((300.0, 300.0)));
    tree.pointer_button(2, true);
    assert!(
        tree.pointer_context().is_empty(),
        "a secondary press outside asks for no menu"
    );
    tree.pointer_button(2, false);
    assert_eq!(tree.take_popup_choices(), [("r1".into(), None)]);
}

#[test]
fn a_second_menu_is_refused_while_one_is_open_and_an_empty_one_answers_at_once() {
    let mut tree = page();
    open(&mut tree, &items(), None);
    let menu = menu::expand(&[item("x")]).unwrap();
    let commands = menu::commands(&menu);
    assert_eq!(
        tree.open_popup_menu("r2".into(), menu.clone(), commands.clone(), None),
        Err(menu::POPUP_OPEN.to_string()),
        "as Windows refuses a second"
    );
    assert!(tree.take_popup_choices().is_empty(), "the open one stays");
    assert!(tree.popup_menu_open());
    tree.escape();
    assert_eq!(tree.take_popup_choices(), [("r1".into(), None)]);

    tree.open_popup_menu("r3".into(), vec![], vec![], None)
        .unwrap();
    assert_eq!(tree.take_popup_choices(), [("r3".into(), None)]);
    assert!(!tree.popup_menu_open());
    tree.open_popup_menu("r4".into(), menu, commands, None)
        .unwrap();
    assert!(tree.popup_menu_open());
}

#[test]
fn the_window_losing_focus_closes_it_with_nothing_chosen() {
    let mut tree = page();
    open(&mut tree, &items(), Some((20.0, 20.0)));
    tree.blur();
    assert!(!tree.popup_menu_open());
    assert_eq!(tree.take_popup_choices(), [("r1".into(), None)]);
}

#[test]
fn at_the_windows_edges_it_flips_to_the_other_side_and_stays_inside() {
    let mut tree = page();
    // Opened at the bottom right corner it ends at the point instead of starting there.
    open(&mut tree, &items(), Some((630.0, 470.0)));
    let (x, y, width, height) = frame(&mut tree, 0);
    assert_eq!((x + width, y + height), (630.0, 470.0));
    // Its submenu has no room on the right: it opens on the left of its row.
    let more = centre(&mut tree, 0, 2);
    tree.pointer_move(more.0, more.1);
    let (sub_x, _, sub_width, _) = frame(&mut tree, 1);
    assert_eq!(sub_x + sub_width, x, "beside the menu, on its left");
    tree.escape();
    tree.escape();
    tree.take_popup_choices();

    // Where neither side fits it is moved in as far as it fits.
    let wide = TrayMenuItem {
        label: Some("A label wide enough not to fit either side of a narrow window".into()),
        ..item("wide")
    };
    let mut narrow = Tree::new(root(vec![]));
    narrow.compute(200.0, 480.0).unwrap();
    open(&mut narrow, &[wide], Some((150.0, 10.0)));
    let (x, _, width, _) = frame(&mut narrow, 0);
    assert!(width > 200.0, "{width}");
    assert_eq!(x, 0.0, "from the window's start");
}

#[test]
fn over_a_modal_it_takes_the_pointer_and_escape() {
    let mut dialog = node(
        "dialog",
        "column",
        json!({"position":"absolute","left":400,"top":300,"width":100,"height":100}),
        vec![],
    );
    dialog.modal = true;
    let mut tree = Tree::new(root(vec![
        node("pad", "pressable", json!({"width":100,"height":40}), vec![]),
        dialog,
    ]));
    tree.compute(640.0, 480.0).unwrap();
    open(&mut tree, &items(), Some((20.0, 20.0)));
    let events = tree.escape();
    assert!(
        events.iter().all(|event| event.kind() != "escape"),
        "Escape is the menu's, not the modal's: {events:?}"
    );
    assert_eq!(tree.take_popup_choices(), [("r1".into(), None)]);

    // The menu opened outside the modal still takes a click on its item: the modal hears of no
    // press outside it.
    open(&mut tree, &items(), Some((20.0, 20.0)));
    let quit = centre(&mut tree, 0, 4);
    let events = click(&mut tree, quit);
    assert!(
        events.iter().all(|event| event.kind() != "outside"),
        "{events:?}"
    );
    assert_eq!(
        tree.take_popup_choices(),
        [("r1".into(), Some(MenuCommand::Item("quit".into())))]
    );
}

#[test]
fn a_menu_taller_than_the_window_scrolls_and_the_page_under_any_menu_holds_still() {
    let mut tree = page();
    let long: Vec<TrayMenuItem> = (0..40).map(|index| item(&format!("i{index}"))).collect();
    open(&mut tree, &long, Some((20.0, 20.0)));
    let (_, y, _, height) = frame(&mut tree, 0);
    assert_eq!((y, height), (0.0, 480.0), "cut to the window");
    let last = |tree: &mut Tree| {
        let item = tree.popup_menu_snapshot_json()["levels"][0]["items"][39].clone();
        item["y"].as_f64().unwrap() + item["height"].as_f64().unwrap()
    };
    assert!(last(&mut tree) > 480.0, "the last items are past its end");

    // The wheel scrolls the menu to its end, and never the page.
    let turn = crate::tree::WheelTurn::new(crate::tree::WheelKind::Plain, (0.0, 5000.0), None);
    tree.pointer_move(30.0, 200.0);
    assert_eq!(tree.wheel_turn(turn, true), (vec![], vec![]));
    assert_eq!(
        last(&mut tree),
        480.0 - 4.0,
        "its last item shows above its padding"
    );
    let first = tree.popup_menu_snapshot_json()["levels"][0]["items"][0]["y"]
        .as_f64()
        .unwrap();
    assert!(first < 0.0, "its first items went up past the window");

    // The keys bring the item they move to into view.
    tree.key("Home");
    assert_eq!(highlighted(&mut tree, 0).as_deref(), Some("i0"));
    let first = tree.popup_menu_snapshot_json()["levels"][0]["items"][0]["y"]
        .as_f64()
        .unwrap();
    assert_eq!(first, 4.0);
    tree.key("ArrowUp");
    assert_eq!(highlighted(&mut tree, 0).as_deref(), Some("i39"));
    assert_eq!(last(&mut tree), 476.0);
    tree.escape();
    tree.take_popup_choices();

    // A menu that fits holds the page still too.
    open(&mut tree, &items(), Some((20.0, 20.0)));
    tree.pointer_move(30.0, 30.0);
    assert_eq!(tree.wheel_turn(turn, true), (vec![], vec![]));
    assert_eq!(frame(&mut tree, 0).1, 20.0);
}

#[test]
fn clipboard_shortcuts_do_nothing_under_an_open_menu() {
    struct Clipboard(Option<String>);
    impl crate::tree::TextClipboard for Clipboard {
        fn text(&mut self) -> Option<String> {
            self.0.clone()
        }
        fn set_text(&mut self, text: String) -> bool {
            self.0 = Some(text);
            true
        }
    }
    let mut tree = page();
    tree.set_text_selection("field", 0, 5, crate::protocol::SelectionDirection::Forward);
    tree.take_interaction_events();
    open(&mut tree, &items(), Some((300.0, 300.0)));
    let mut clipboard = Clipboard(Some("pasted".into()));
    for action in [EditAction::Copy, EditAction::Cut, EditAction::Paste] {
        assert_eq!(
            tree.clipboard_edit(action, &mut clipboard),
            Some(vec![]),
            "{action:?}"
        );
    }
    assert_eq!(clipboard.0.as_deref(), Some("pasted"), "nothing copied");
    assert_eq!(
        tree.entries["field"].node.extra().value.as_deref(),
        Some("hello world"),
        "nothing cut or pasted"
    );
    assert!(tree.popup_menu_open());
}

#[test]
fn right_to_left_it_opens_leftwards_with_its_submenus_and_swaps_left_and_right() {
    let mut field = node("field", "input", json!({"width":240,"height":40}), vec![]);
    field.extra_mut().value = Some("hello".into());
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({"textDirection":"rtl"}),
        vec![field],
    ));
    tree.compute(640.0, 480.0).unwrap();
    open(&mut tree, &items(), Some((500.0, 20.0)));
    let (x, _, width, _) = frame(&mut tree, 0);
    assert_eq!(x + width, 500.0, "its right edge at the point");
    tree.key("ArrowUp");
    tree.key("ArrowUp");
    tree.key("ArrowRight");
    assert_eq!(levels(&mut tree), 1, "Right does not open a submenu");
    tree.key("ArrowLeft");
    assert_eq!(levels(&mut tree), 2, "Left does");
    assert_eq!(highlighted(&mut tree, 1).as_deref(), Some("a"));
    let (sub_x, _, sub_width, _) = frame(&mut tree, 1);
    assert_eq!(sub_x + sub_width, x, "on the menu's left");
    tree.key("ArrowRight");
    assert_eq!(levels(&mut tree), 1, "Right closes it");

    // Near the left edge the submenu flips to the right of its row.
    tree.escape();
    tree.take_popup_choices();
    open(&mut tree, &items(), Some((250.0, 20.0)));
    let (x, _, width, _) = frame(&mut tree, 0);
    let more = centre(&mut tree, 0, 2);
    tree.pointer_move(more.0, more.1);
    assert_eq!(frame(&mut tree, 1).0, x + width);
}

#[test]
fn radio_checkbox_and_edit_items_show_and_report_what_they_do() {
    let mut tree = page();
    let radio = |id: &str, checked: bool| TrayMenuItem {
        radio: Some("size".into()),
        checked: Some(checked),
        ..item(id)
    };
    let mut mute = item("mute");
    mute.checked = Some(true);
    let mut save = item("save");
    save.accelerator = Some("Ctrl+S".into());
    let edit = TrayMenuItem {
        role: Some("edit".into()),
        ..Default::default()
    };
    open(
        &mut tree,
        &[radio("s", false), radio("l", true), mute, save, edit],
        Some((10.0, 10.0)),
    );
    let level = tree.popup_menu_snapshot_json()["levels"][0].clone();
    assert_eq!(level["items"][1]["checked"], true);
    assert_eq!(level["items"][1]["radio"], "size");
    assert_eq!(level["items"][2]["checked"], true);
    assert_eq!(level["items"][2]["radio"], Value::Null);
    assert_eq!(level["items"][4]["label"], "Edit");
    let edit = centre(&mut tree, 0, 4);
    tree.pointer_move(edit.0, edit.1);
    let paste = centre(&mut tree, 1, 5);
    click(&mut tree, paste);
    assert_eq!(
        tree.take_popup_choices(),
        [("r1".into(), Some(MenuCommand::Edit(EditAction::Paste)))]
    );
}

#[test]
fn an_edit_action_acts_on_the_field_focus_left_with_its_selection() {
    let mut tree = page();
    tree.set_text_selection("field", 0, 5, crate::protocol::SelectionDirection::Forward);
    tree.take_interaction_events();
    // A drawn menu's item (or another window) took the focus.
    tree.focus("pad");
    assert_eq!(tree.focused.as_deref(), Some("pad"));
    let events = tree.restore_left_field();
    assert_eq!(tree.focused.as_deref(), Some("field"));
    assert!(
        events
            .iter()
            .any(|event| event.kind() == "blur" && event["id"] == "pad")
    );
    assert_eq!(
        tree.text_selection("field"),
        Some((0, 5, crate::protocol::SelectionDirection::Forward)),
        "the field has the selection it had"
    );
    tree.edit_action(EditAction::Delete);
    assert_eq!(
        tree.entries["field"].node.extra().value.as_deref(),
        Some(" world")
    );
    assert!(
        tree.restore_left_field().is_empty(),
        "a focused field keeps the focus"
    );

    // Focus going back to the window and a DOM blur() leave no field to restore.
    tree.focus("pad");
    tree.release_focus();
    assert!(tree.restore_left_field().is_empty());
    assert_eq!(tree.focused, None);

    // The window losing the focus (a tray menu took the foreground) keeps it.
    tree.focus("field");
    tree.blur();
    tree.restore_left_field();
    assert_eq!(tree.focused.as_deref(), Some("field"));
}

#[test]
fn linux_raises_an_unfocused_window_for_its_drawn_menu_and_refuses_an_unseen_one() {
    use crate::runtime::popup_menu_window;
    // Asked for from a tray click or a timer, the menu would show without the keyboard.
    assert_eq!(popup_menu_window(false, false, false), Ok(true));
    assert_eq!(popup_menu_window(false, true, false), Ok(false));
    // Windows kept in the background (TARVE_BACKGROUND) never take the focus.
    assert_eq!(popup_menu_window(false, false, true), Ok(false));
    let unseen = popup_menu_window(true, true, false).unwrap_err();
    assert!(unseen.contains("hidden or minimized"), "{unseen}");
}
