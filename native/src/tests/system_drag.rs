//! Drags from other apps over the window, an element's drag image, and the auto-scroll every
//! drag gets at a scroll area's edge.
use super::*;
use crate::protocol::DragData;
use crate::tree::system_drag::{ALL_EFFECTS, DragKinds, DropEffect};

fn data_target(id: &str, size: f32, effect: Option<DropEffect>, children: Vec<Node>) -> Node {
    let mut zone = node(id, "view", json!({"width": size, "height": size}), children);
    zone.extra_mut().data_drop_target = true;
    zone.extra_mut().drop_effect = effect;
    zone
}

fn text_kind() -> DragKinds {
    DragKinds {
        text: true,
        ..Default::default()
    }
}

#[test]
fn drags_from_other_apps_reach_the_innermost_data_target_and_take_its_effect() {
    let inner = data_target("inner", 40.0, None, vec![]);
    let mut off = data_target("off", 100.0, None, vec![]);
    off.disabled = true;
    let zones = vec![
        data_target("outer", 100.0, Some(DropEffect::Move), vec![inner]),
        off,
        data_target("refuses", 100.0, Some(DropEffect::None), vec![]),
    ];
    let mut tree = Tree::new(node("root", "window", json!({"direction": "row"}), zones));
    tree.compute(400.0, 200.0).unwrap();

    let events = tree.system_drag_over((10.0, 10.0), text_kind(), ALL_EFFECTS, &[]);
    assert_eq!(
        events,
        vec![
            json!({"type":"dataDragEnter", "id":"inner", "x":10.0, "y":10.0,
            "types":["text"], "effects":["copy", "move", "link"]})
        ]
    );
    assert_eq!(
        tree.system_drop_effect(),
        DropEffect::Copy,
        "copy unless the target says"
    );
    assert_eq!(
        tree.system_drag_over((12.0, 10.0), text_kind(), ALL_EFFECTS, &[]),
        vec![json!({"type":"dataDragOver", "id":"inner", "x":12.0, "y":10.0})]
    );
    assert_eq!(
        tree.system_drag_over((80.0, 80.0), text_kind(), ALL_EFFECTS, &[]),
        vec![
            json!({"type":"dataDragLeave", "id":"inner"}),
            json!({"type":"dataDragEnter", "id":"outer", "x":80.0, "y":80.0,
                "types":["text"], "effects":["copy", "move", "link"]}),
        ]
    );
    assert_eq!(tree.system_drop_effect(), DropEffect::Move);
    let copy_only = DropEffect::Copy.bit();
    tree.system_drag_over((80.0, 80.0), text_kind(), copy_only, &[]);
    assert_eq!(
        tree.system_drop_effect(),
        DropEffect::None,
        "a move its source does not allow"
    );
    assert_eq!(
        tree.system_drag_over((150.0, 50.0), text_kind(), ALL_EFFECTS, &[]),
        vec![json!({"type":"dataDragLeave", "id":"outer"})],
        "a disabled target takes nothing"
    );
    tree.system_drag_over((250.0, 50.0), text_kind(), ALL_EFFECTS, &[]);
    assert_eq!(tree.system_drop_effect(), DropEffect::None);
    let data = DragData {
        text: Some("hello".into()),
        ..Default::default()
    };
    let (events, effect) = tree.system_drop((250.0, 50.0), &data, ALL_EFFECTS, None);
    assert_eq!(effect, DropEffect::None);
    assert_eq!(
        events,
        vec![json!({"type":"dataDragLeave", "id":"refuses"})],
        "a refused drop drops nothing"
    );

    let data = DragData {
        text: Some("hello".into()),
        urls: vec!["https://a.test/".into()],
        ..Default::default()
    };
    tree.system_drag_over((10.0, 10.0), DragKinds::of(&data), ALL_EFFECTS, &[]);
    let (events, effect) = tree.system_drop((10.0, 10.0), &data, ALL_EFFECTS, None);
    assert_eq!(effect, DropEffect::Copy);
    assert_eq!(
        events,
        vec![
            json!({"type":"dataDrop", "id":"inner", "x":10.0, "y":10.0, "effect":"copy",
            "text":"hello", "urls":["https://a.test/"]})
        ]
    );
    assert!(
        tree.system_drag_leave().is_empty(),
        "the drop ended the drag"
    );
}

#[test]
fn files_from_other_apps_reach_file_and_data_targets_alike() {
    let mut files = node(
        "files",
        "view",
        json!({"width": 100, "height": 100}),
        vec![],
    );
    files.file_drop_target = true;
    let zones = vec![files, data_target("data", 100.0, None, vec![])];
    let mut tree = Tree::new(node("root", "window", json!({"direction": "row"}), zones));
    tree.compute(400.0, 200.0).unwrap();
    let paths = vec!["C:/a.txt".to_string()];
    let kinds = DragKinds {
        files: true,
        ..Default::default()
    };
    assert_eq!(
        tree.system_drag_over((50.0, 50.0), kinds, ALL_EFFECTS, &paths),
        vec![json!({"type":"fileDragEnter", "id":"files", "paths":["C:/a.txt"]})]
    );
    assert_eq!(
        tree.system_drop_effect(),
        DropEffect::Copy,
        "files are copied where no data target is"
    );
    let data = DragData {
        paths: paths.clone(),
        ..Default::default()
    };
    let (events, _) = tree.system_drop((150.0, 50.0), &data, ALL_EFFECTS, None);
    assert_eq!(
        events,
        vec![
            json!({"type":"fileDragLeave", "id":"files"}),
            json!({"type":"fileDrop", "paths":["C:/a.txt"], "x":150.0, "y":50.0}),
            json!({"type":"dataDrop", "id":"data", "x":150.0, "y":50.0, "effect":"copy",
                "paths":["C:/a.txt"]}),
        ]
    );
}

#[test]
fn a_scripted_drop_carries_the_images_straight_pixels() {
    let mut tree = Tree::new(root(vec![data_target("zone", 100.0, None, vec![])]));
    tree.compute(200.0, 200.0).unwrap();
    let data: DragData = serde_json::from_value(json!({
        "image": {"kind":"rgba", "key":"k", "data":"gAAAgA==", "width":1, "height":1, "premultiplied":true}
    }))
    .unwrap();
    let events = tree
        .scripted_system_drag("drop", (50.0, 50.0), Some(&data), &[])
        .unwrap();
    assert_eq!(
        events,
        vec![
            json!({"type":"dataDrop", "id":"zone", "x":50.0, "y":50.0, "effect":"copy",
            "image":{"width":1, "height":1, "rgba":"/wAAgA=="}})
        ]
    );
    let [Event::DataDrop(drop)] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(
        &drop.image.as_ref().unwrap().rgba[..],
        [255, 0, 0, 128],
        "premultiplied (128, 0, 0, 128) is straight red at half alpha"
    );
}

#[test]
fn an_image_dropped_where_no_target_takes_it_leaves_no_bytes_for_the_host_to_take() {
    let mut tree = Tree::new(root(vec![data_target("zone", 100.0, None, vec![])]));
    tree.compute(200.0, 200.0).unwrap();
    let data: DragData = serde_json::from_value(json!({
        "paths": ["C:/a.png"],
        "image": {"kind":"rgba", "key":"k", "data":"gAAAgA==", "width":1, "height":1, "premultiplied":true}
    }))
    .unwrap();
    // An event's bytes become a handle only as it is written for the host: none here.
    let events = tree
        .scripted_system_drag("drop", (150.0, 150.0), Some(&data), &[])
        .unwrap();
    assert!(
        events.iter().all(|event| event.kind() != "dataDrop"),
        "{events:?}"
    );
}

/// 20 rows 40 px tall.
fn rows() -> Vec<Node> {
    (0..20)
        .map(|i| {
            node(
                &format!("row{i}"),
                "view",
                json!({"height": 40, "shrink": 0}),
                vec![],
            )
        })
        .collect()
}

/// A page of a data and file drop target (0..100), a pointer drop target (100..200) and a list
/// (200..300, 200 px tall) under `layers`, all 400 x 300.
fn page_under(layers: Vec<Node>) -> Tree {
    let mut zone = data_target("zone", 100.0, None, vec![]);
    zone.file_drop_target = true;
    let mut lane = node("lane", "view", json!({"width": 100, "height": 100}), vec![]);
    lane.drop_target = true;
    let list = node(
        "list",
        "scroll",
        json!({"width": 100, "height": 200, "shrink": 0}),
        rows(),
    );
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({"direction": "row"}),
        [vec![zone, lane, list], layers].concat(),
    ));
    tree.compute(400.0, 300.0).unwrap();
    tree
}

fn card(style: serde_json::Value) -> Node {
    serde_json::from_value(json!({
        "id": "card", "kind": "pressable", "draggable": true, "children": [], "style": style
    }))
    .unwrap()
}

fn portal(id: &str, style: serde_json::Value, children: Vec<Node>) -> Node {
    let mut layer = node(id, "view", style, children);
    layer.portal = true;
    layer
}

fn text_and_files() -> (DragKinds, DragData) {
    let data = DragData {
        text: Some("hello".into()),
        paths: vec!["C:/a.txt".into()],
        ..Default::default()
    };
    (DragKinds::of(&data), data)
}

#[test]
fn nothing_behind_an_open_modal_takes_drops_or_scrolls() {
    // As the core Modal makes it: a portal overlay over the window holding the modal panel.
    let mut panel = node(
        "panel",
        "column",
        json!({"width": 100, "height": 60, "pointerEvents": "block"}),
        vec![card(json!({"width": 60, "height": 40}))],
    );
    panel.modal = true;
    let mut overlay = node(
        "overlay",
        "pressable",
        json!({"position": "absolute", "top": 0, "right": 0, "bottom": 0, "left": 0,
            "align": "center", "justify": "center", "pointerEvents": "block"}),
        vec![panel],
    );
    overlay.portal = true;
    let mut tree = page_under(vec![overlay]);
    let (kinds, data) = text_and_files();

    assert_eq!(
        tree.system_drag_over((50.0, 50.0), kinds, ALL_EFFECTS, &data.paths),
        Vec::<Event>::new(),
        "the target behind the modal hears no drag"
    );
    let (events, _) = tree.system_drop((50.0, 50.0), &data, ALL_EFFECTS, None);
    assert_eq!(
        events,
        vec![json!({"type":"fileDrop", "paths":["C:/a.txt"], "x":50.0, "y":50.0})],
        "nor a drop: the files reach the window alone"
    );

    tree.advance_motion(1000.0);
    tree.system_drag_over((280.0, 195.0), kinds, ALL_EFFECTS, &data.paths);
    tree.advance_motion(1200.0);
    assert_eq!(scroll_of(&tree, "list"), 0.0, "the list behind it stays");
    tree.system_drag_leave();

    // A card dragged out of the dialog over the page.
    tree.pointer_move(160.0, 130.0);
    tree.pointer_down();
    let events = tree.pointer_move(150.0, 50.0);
    assert_eq!(
        events.last().unwrap()["over"],
        serde_json::Value::Null,
        "an in-app drop target behind it is not over"
    );
}

#[test]
fn a_drop_on_an_overlay_above_a_target_lands_nowhere() {
    let popover = portal(
        "popover",
        json!({"position": "absolute", "left": 20, "top": 20, "width": 160, "height": 40}),
        vec![data_target("inside", 20.0, None, vec![])],
    );
    let card_holder = node(
        "holder",
        "view",
        json!({"position": "absolute", "left": 300, "top": 200}),
        vec![card(json!({"width": 60, "height": 40}))],
    );
    let mut tree = page_under(vec![popover, card_holder]);
    let (kinds, data) = text_and_files();

    assert_eq!(
        tree.system_drag_over((60.0, 30.0), kinds, ALL_EFFECTS, &data.paths),
        Vec::<Event>::new(),
        "the popover over the target is what the drag is over"
    );
    let (events, _) = tree.system_drop((60.0, 30.0), &data, ALL_EFFECTS, None);
    assert_eq!(
        events,
        vec![json!({"type":"fileDrop", "paths":["C:/a.txt"], "x":60.0, "y":30.0})]
    );
    assert_eq!(
        tree.system_drag_over((25.0, 25.0), text_kind(), ALL_EFFECTS, &[])[0]["id"],
        "inside",
        "a target in the popover takes it"
    );
    assert_eq!(
        tree.system_drag_over((50.0, 80.0), text_kind(), ALL_EFFECTS, &[])[1]["id"],
        "zone",
        "past the popover the target beneath does"
    );
    tree.system_drag_leave();

    tree.pointer_move(310.0, 210.0);
    tree.pointer_down();
    let over = |events: Vec<Event>| events.last().unwrap()["over"].clone();
    assert_eq!(
        over(tree.pointer_move(150.0, 30.0)),
        serde_json::Value::Null,
        "nor does an in-app drag over the popover reach the drop target beneath"
    );
    assert_eq!(over(tree.pointer_move(150.0, 80.0)), json!("lane"));
}

#[test]
fn a_selection_dragged_past_the_windows_top_left_corner_scrolls_up() {
    let text: String = (0..200).map(|line| format!("line {line}\n")).collect();
    let editor: Node = serde_json::from_value(json!({
        "id":"root","kind":"window","children":[
            {"id":"editor","kind":"textarea","value":text,"style":{"width":200,"height":100},"children":[]}
        ]
    }))
    .unwrap();
    let mut tree = Tree::new(editor);
    tree.compute(240.0, 300.0).unwrap();
    tree.pointer_move(50.0, 50.0);
    tree.wheel_2d(0.0, 400.0);
    let scrolled = scroll_of(&tree, "editor");
    assert!(scrolled > 0.0);
    tree.advance_motion(1000.0);
    tree.pointer_down();
    // As the system reports it: the pointer leaves the window, then moves on outside.
    tree.pointer_leave();
    tree.pointer_move(-20.0, -20.0);
    let followed = scroll_of(&tree, "editor");
    assert!(followed > 0.0);
    tree.advance_motion(1200.0);
    assert!(
        scroll_of(&tree, "editor") < followed,
        "it scrolls up ({} < {followed})",
        scroll_of(&tree, "editor")
    );
}

/// A draggable card above a list 200 px tall of 20 rows 40 px tall (600 px to scroll).
fn list_fixture() -> Tree {
    let card = card(json!({"width": 60, "height": 40, "shrink": 0}));
    let list = node(
        "list",
        "scroll",
        json!({"width": 200, "height": 200, "shrink": 0}),
        rows(),
    );
    let mut tree = Tree::new(node("root", "window", json!({}), vec![card, list]));
    tree.compute(300.0, 300.0).unwrap();
    tree
}

fn scroll_of(tree: &Tree, id: &str) -> f64 {
    tree.entries.get(id).unwrap().scroll
}

/// How far a card dragged to `y` scrolls the list in 200 ms.
fn scrolled_by_drag_at(y: f64) -> f64 {
    let mut tree = list_fixture();
    tree.advance_motion(1000.0);
    tree.pointer_move(10.0, 10.0);
    tree.pointer_down();
    tree.pointer_move(30.0, y);
    tree.advance_motion(1200.0);
    scroll_of(&tree, "list")
}

#[test]
fn a_drag_at_a_scroll_areas_edge_scrolls_it_faster_toward_the_edge() {
    let (shallow, deep) = (scrolled_by_drag_at(225.0), scrolled_by_drag_at(238.0));
    assert!(shallow > 0.0, "the edge zone scrolls ({shallow})");
    assert!(
        deep > shallow,
        "nearer the edge scrolls faster ({deep} > {shallow})"
    );
    assert_eq!(
        scrolled_by_drag_at(140.0),
        0.0,
        "the middle scrolls nothing"
    );
}

#[test]
fn auto_scroll_stops_when_the_drag_ends_and_asks_no_frames_otherwise() {
    let mut tree = list_fixture();
    tree.advance_motion(1000.0);
    tree.pointer_move(10.0, 10.0);
    tree.pointer_down();
    tree.pointer_move(30.0, 140.0);
    assert_eq!(
        tree.next_clock_tick_ms(),
        None,
        "a drag away from every edge needs no frames"
    );
    tree.pointer_move(30.0, 236.0);
    assert!(
        tree.next_clock_tick_ms().is_some(),
        "at the edge it scrolls on frames"
    );
    tree.advance_motion(1100.0);
    let moved = tree.take_motion_events();
    assert!(
        moved
            .iter()
            .any(|event| event["type"] == "dragMove" && event["id"] == "card"),
        "the drag sees what scrolled under it"
    );
    let scrolled = scroll_of(&tree, "list");
    assert!(scrolled > 0.0);
    tree.pointer_up();
    tree.advance_motion(1300.0);
    assert_eq!(scroll_of(&tree, "list"), scrolled, "the drop stops it");
    assert_eq!(tree.next_clock_tick_ms(), None);
    tree.pointer_move(30.0, 236.0);
    assert_eq!(
        tree.next_clock_tick_ms(),
        None,
        "a pointer resting at the edge without a drag scrolls nothing"
    );
}

#[test]
fn a_drag_from_another_app_scrolls_the_area_under_it_until_it_leaves() {
    let mut tree = list_fixture();
    tree.advance_motion(1000.0);
    tree.system_drag_over((100.0, 236.0), text_kind(), ALL_EFFECTS, &[]);
    tree.advance_motion(1200.0);
    let scrolled = scroll_of(&tree, "list");
    assert!(scrolled > 0.0);
    tree.system_drag_over((100.0, 44.0), text_kind(), ALL_EFFECTS, &[]);
    tree.advance_motion(1400.0);
    assert!(
        scroll_of(&tree, "list") < scrolled,
        "the top edge scrolls back up"
    );
    tree.system_drag_leave();
    let left = scroll_of(&tree, "list");
    tree.advance_motion(1600.0);
    assert_eq!(scroll_of(&tree, "list"), left, "leaving stops it");
    assert_eq!(tree.next_clock_tick_ms(), None);
}

#[test]
fn a_text_selection_dragged_past_its_text_area_scrolls_it_and_selects_on() {
    let text: String = (0..200).map(|line| format!("line {line}\n")).collect();
    let editor: Node = serde_json::from_value(json!({
        "id":"root","kind":"window","children":[
            {"id":"editor","kind":"textarea","value":text,"style":{"width":200,"height":100},"children":[]}
        ]
    }))
    .unwrap();
    let mut tree = Tree::new(editor);
    tree.compute(240.0, 300.0).unwrap();
    tree.advance_motion(1000.0);
    tree.pointer_move(20.0, 10.0);
    tree.pointer_down();
    tree.pointer_move(20.0, 150.0);
    let before = tree.selected_text().unwrap_or_default().len();
    tree.advance_motion(1200.0);
    assert!(scroll_of(&tree, "editor") > 0.0, "it scrolls below its end");
    let after = tree.selected_text().unwrap_or_default().len();
    assert!(
        after > before,
        "the selection follows the scroll ({after} > {before})"
    );
    tree.pointer_up();
    let scrolled = scroll_of(&tree, "editor");
    tree.advance_motion(1400.0);
    assert_eq!(scroll_of(&tree, "editor"), scrolled);
}

#[test]
fn an_element_renders_as_it_shows_for_its_drag_image() {
    let card = node(
        "card",
        "view",
        json!({"width": 40, "height": 30, "background": "#ff0000"}),
        vec![],
    );
    let spacer = node("spacer", "view", json!({"height": 20}), vec![]);
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({"background": "#0000ff"}),
        vec![spacer, card],
    ));
    tree.compute(200.0, 200.0).unwrap();
    let image = tree.render_element("card", 2.0, 512).unwrap();
    assert_eq!((image.width, image.height), (80, 60), "2 device px a px");
    assert_eq!(image.scale, 2.0);
    assert_eq!((image.x, image.y), (0.0, 20.0));
    let at = |x: usize, y: usize| {
        let index = (y * image.width as usize + x) * 4;
        image.rgba[index..index + 4].to_vec()
    };
    assert_eq!(at(40, 30), [255, 0, 0, 255], "its own red");
    let small = tree.render_element("card", 2.0, 40).unwrap();
    assert!(
        small.width <= 40 && small.height <= 40,
        "fitted to the largest side"
    );
    assert_eq!(small.scale, 1.0, "its scale shrinks with it");
}
