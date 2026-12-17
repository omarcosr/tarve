//! CSS `visibility`, `position: sticky`, `order`, `flex-wrap: wrap-reverse` and
//! `grid-auto-flow` in the native tree.
use super::*;

fn pressable(id: &str, style: serde_json::Value) -> Node {
    let mut node = node(id, "pressable", style, vec![]);
    node.focus_target = true;
    node
}

/// Where Tab goes from nothing focused, once round.
fn tab_order(tree: &mut Tree) -> Vec<String> {
    tree.blur();
    let mut order = Vec::new();
    loop {
        tree.key("Tab");
        let Some(id) = tree.focused.clone() else {
            break;
        };
        if order.contains(&id) {
            break;
        }
        order.push(id);
    }
    tree.take_interaction_events();
    order
}

fn rgb(r: u8, g: u8, b: u8) -> vello::peniko::Color {
    vello::peniko::Color::from_rgb8(r, g, b)
}

fn painted_colours(tree: &mut Tree) -> Vec<vello::peniko::Color> {
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    recorder.fills.iter().map(|(colour, _)| *colour).collect()
}

/// A hidden panel over a pressable, holding a pressable of its own and a `visible` one.
fn veiled_doc(panel_visibility: &str) -> Node {
    let under = pressable(
        "under",
        json!({"position":"absolute","left":0,"top":0,"width":200,"height":100}),
    );
    let veiled = pressable(
        "veiled",
        json!({"width":200,"height":40,"shrink":0,"background":"#ff0000"}),
    );
    let shown = pressable(
        "shown",
        json!({"width":60,"height":30,"shrink":0,"visibility":"visible","background":"#00ff00"}),
    );
    let panel = node(
        "panel",
        "column",
        json!({"position":"absolute","left":0,"top":0,"width":200,"height":100,
            "visibility":panel_visibility,"background":"#0000ff"}),
        vec![veiled, shown],
    );
    let stack = node(
        "stack",
        "view",
        json!({"position":"relative","width":200,"height":100,"shrink":0}),
        vec![under, panel],
    );
    let after = pressable("after", json!({"width":20,"height":20,"shrink":0}));
    root(vec![node(
        "page",
        "column",
        json!({"width":200}),
        vec![stack, after],
    )])
}

#[test]
fn a_hidden_box_keeps_its_space_and_paints_nothing_but_a_visible_descendant() {
    let mut shown_tree = Tree::new(veiled_doc("visible"));
    shown_tree.compute(400.0, 400.0).unwrap();
    let mut tree = Tree::new(veiled_doc("hidden"));
    tree.compute(400.0, 400.0).unwrap();
    for id in ["panel", "veiled", "shown", "after"] {
        assert_eq!(
            tree.entries[id].rect, shown_tree.entries[id].rect,
            "{id} is laid out as if shown"
        );
    }
    let colours = painted_colours(&mut tree);
    assert!(
        !colours.contains(&rgb(0, 0, 255)),
        "the panel paints nothing"
    );
    assert!(!colours.contains(&rgb(255, 0, 0)), "nor what inherits it");
    assert!(colours.contains(&rgb(0, 255, 0)), "a visible child shows");
    let colours = painted_colours(&mut shown_tree);
    assert!(colours.contains(&rgb(0, 0, 255)) && colours.contains(&rgb(255, 0, 0)));
}

#[test]
fn the_pointer_passes_through_a_hidden_box_to_what_is_under_it() {
    let mut tree = Tree::new(veiled_doc("hidden"));
    tree.compute(400.0, 400.0).unwrap();
    let veiled = tree.entries["veiled"].rect;
    tree.pointer_move(veiled.x0 + 100.0, veiled.y0 + 10.0);
    assert_eq!(tree.hovered.as_deref(), Some("under"));
    let shown = tree.entries["shown"].rect;
    tree.pointer_move(shown.x0 + 10.0, shown.y0 + 10.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("shown"),
        "a visible child takes it"
    );
    // Shown again, the panel's own child takes it.
    tree.set_nodes(vec![
        serde_json::from_value(json!({"id":"panel","style":{"position":"absolute","left":0,
            "top":0,"width":200,"height":100,"visibility":"visible"}}))
        .unwrap(),
    ])
    .unwrap();
    tree.compute(400.0, 400.0).unwrap();
    tree.pointer_move(veiled.x0 + 100.0, veiled.y0 + 10.0);
    assert_eq!(tree.hovered.as_deref(), Some("veiled"));
}

#[test]
fn a_hidden_box_takes_no_focus_and_a_focused_one_hidden_loses_it() {
    let mut tree = Tree::new(veiled_doc("hidden"));
    tree.compute(400.0, 400.0).unwrap();
    assert_eq!(tab_order(&mut tree), ["under", "shown", "after"]);
    tree.blur();
    tree.focus("veiled");
    assert_eq!(tree.focused, None, "focus() skips it too");
    tree.focus("shown");
    assert_eq!(tree.focused.as_deref(), Some("shown"));
    tree.take_interaction_events();
    tree.set_nodes(vec![
        serde_json::from_value(json!({"id":"shown","style":{"width":60,"height":30,
            "shrink":0,"visibility":"hidden"}}))
        .unwrap(),
    ])
    .unwrap();
    tree.compute(400.0, 400.0).unwrap();
    assert_eq!(tree.focused, None);
    let events = tree.take_interaction_events();
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "blur" && event["id"] == "shown"),
        "{events:?}"
    );
}

#[test]
fn visibility_transitions_discretely_shown_while_either_end_is_visible() {
    let doc = |visibility: &str| {
        root(vec![node(
            "fade",
            "view",
            json!({"width":40,"height":40,"background":"#ff0000","visibility":visibility,
                "transition":{"visibility":{"duration":100,"easing":"linear"}}}),
            vec![],
        )])
    };
    let mut tree = Tree::new(doc("visible"));
    tree.compute(400.0, 400.0).unwrap();
    let start = tree.motion_time_ms();
    tree.update(doc("hidden"));
    tree.compute(400.0, 400.0).unwrap();
    tree.advance_motion(start + 50.0);
    assert!(
        painted_colours(&mut tree).contains(&rgb(255, 0, 0)),
        "visible to hidden shows until it ends"
    );
    tree.advance_motion(start + 200.0);
    assert!(!painted_colours(&mut tree).contains(&rgb(255, 0, 0)));
    let start = tree.motion_time_ms();
    tree.update(doc("visible"));
    tree.compute(400.0, 400.0).unwrap();
    tree.advance_motion(start + 10.0);
    assert!(
        painted_colours(&mut tree).contains(&rgb(255, 0, 0)),
        "hidden to visible shows from the start"
    );
}

/// A 200×100 scroll area: two sections each with a header sticky at the top (20 px) over a
/// 100 px body, 200 px more, and a footer sticky at the bottom.
fn sticky_doc() -> Node {
    let header = |id: &str| {
        pressable(
            id,
            json!({"position":"sticky","top":0,"height":20,"shrink":0,"background":"#ff0000"}),
        )
    };
    let section = |n: u8| {
        node(
            &format!("section{n}"),
            "column",
            json!({"shrink":0}),
            vec![
                header(&format!("header{n}")),
                pressable(&format!("body{n}"), json!({"height":100,"shrink":0})),
            ],
        )
    };
    let filler = node("filler", "view", json!({"height":200,"shrink":0}), vec![]);
    let footer = pressable(
        "footer",
        json!({"position":"sticky","bottom":0,"height":20,"shrink":0}),
    );
    root(vec![node(
        "scroll",
        "scroll",
        json!({"width":200,"height":100,"shrink":0}),
        vec![section(1), section(2), filler, footer],
    )])
}

#[test]
fn sticky_boxes_keep_to_the_scroll_view_inside_their_containing_block() {
    let mut tree = Tree::new(sticky_doc());
    tree.compute(400.0, 400.0).unwrap();
    let view = tree.entries["scroll"].rect;
    let laid_out: Vec<vello::kurbo::Rect> = ["header1", "header2", "footer"]
        .iter()
        .map(|id| tree.entries[*id].rect)
        .collect();
    let layouts = tree.whole_layouts;
    // Where each shows, from the top of the view, at each scroll.
    let top = |tree: &Tree, id: &str| tree.visible_rect(id).unwrap().y0 - view.y0;
    for (scroll, header1, header2) in [
        (0.0, 0.0, 120.0),
        (50.0, 0.0, 70.0),
        // Its section ends: it goes with it.
        (110.0, -10.0, 10.0),
        (200.0, -100.0, 0.0),
        (230.0, -130.0, -10.0),
    ] {
        tree.scroll_to_2d("scroll", 0.0, scroll);
        tree.compute(400.0, 400.0).unwrap();
        assert_eq!(top(&tree, "header1"), header1, "header1 at {scroll}");
        assert_eq!(top(&tree, "header2"), header2, "header2 at {scroll}");
        // Laid out 440 px down, the footer shows at the bottom until its place comes up.
        assert_eq!(top(&tree, "footer"), 80.0, "footer at {scroll}");
    }
    tree.scroll_to_2d("scroll", 0.0, 360.0);
    tree.compute(400.0, 400.0).unwrap();
    assert_eq!(top(&tree, "footer"), 80.0);
    assert_eq!(tree.whole_layouts, layouts, "scrolling lays nothing out");
    let now: Vec<vello::kurbo::Rect> = ["header1", "header2", "footer"]
        .iter()
        .map(|id| tree.entries[*id].rect)
        .collect();
    assert_eq!(now, laid_out, "the boxes stay where layout put them");
}

#[test]
fn a_sticky_box_takes_the_pointer_and_paints_where_it_shows() {
    let mut tree = Tree::new(sticky_doc());
    tree.compute(400.0, 400.0).unwrap();
    let view = tree.entries["scroll"].rect;
    tree.scroll_to_2d("scroll", 0.0, 50.0);
    tree.compute(400.0, 400.0).unwrap();
    // The body scrolled under the header: the header, over it, takes the pointer.
    tree.pointer_move(view.x0 + 10.0, view.y0 + 5.0);
    assert_eq!(tree.hovered.as_deref(), Some("header1"));
    tree.pointer_move(view.x0 + 10.0, view.y0 + 25.0);
    assert_eq!(tree.hovered.as_deref(), Some("body1"));
    tree.pointer_move(view.x0 + 10.0, view.y1 - 5.0);
    assert_eq!(tree.hovered.as_deref(), Some("footer"));
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    let header = recorder
        .fills
        .iter()
        .filter(|(colour, _)| *colour == rgb(255, 0, 0))
        .map(|(_, rect)| rect.y0 - view.y0)
        .collect::<Vec<_>>();
    assert!(
        header.contains(&0.0),
        "header1 painted at the top: {header:?}"
    );
    tree.scroll_to_2d("scroll", 0.0, 110.0);
    tree.compute(400.0, 400.0).unwrap();
    tree.pointer_move(view.x0 + 10.0, view.y0 + 5.0);
    assert_eq!(tree.hovered.as_deref(), Some("header1"));
    tree.pointer_move(view.x0 + 10.0, view.y0 + 15.0);
    assert_eq!(tree.hovered.as_deref(), Some("header2"));
}

#[test]
fn order_places_flex_and_grid_items_and_keeps_document_order_among_equals() {
    let item = |id: &str, order: i32| {
        node(
            id,
            "view",
            json!({"width":20,"height":20,"order":order,"shrink":0}),
            vec![],
        )
    };
    let row = node(
        "row",
        "row",
        json!({"width":200}),
        vec![
            item("a", 2),
            item("b", 0),
            item("c", 1),
            item("d", -1),
            item("e", 0),
        ],
    );
    let grid = node(
        "grid",
        "view",
        json!({"display":"grid","columns":"20px 20px","width":40}),
        vec![item("g1", 1), item("g2", 0), item("g3", 0)],
    );
    let mut tree = Tree::new(root(vec![row, grid]));
    tree.compute(400.0, 400.0).unwrap();
    let x = |id: &str| tree.entries[id].rect.x0 - tree.entries["row"].rect.x0;
    assert_eq!(
        ["d", "b", "e", "c", "a"].map(x),
        [0.0, 20.0, 40.0, 60.0, 80.0]
    );
    let at = |id: &str| {
        let (rect, grid) = (tree.entries[id].rect, tree.entries["grid"].rect);
        (rect.x0 - grid.x0, rect.y0 - grid.y0)
    };
    assert_eq!(
        ["g2", "g3", "g1"].map(at),
        [(0.0, 0.0), (20.0, 0.0), (0.0, 20.0)]
    );
}

#[test]
fn wrap_reverse_stacks_flex_lines_from_the_cross_end() {
    let item = |id: &str| node(id, "view", json!({"width":60,"height":10}), vec![]);
    let row = |id: &str, wrap: serde_json::Value| {
        node(
            id,
            "row",
            json!({"width":100,"wrap":wrap}),
            vec![
                item(&format!("{id}-a")),
                item(&format!("{id}-b")),
                item(&format!("{id}-c")),
            ],
        )
    };
    let mut tree = Tree::new(root(vec![
        row("forward", json!(true)),
        row("reverse", json!("reverse")),
    ]));
    tree.compute(400.0, 400.0).unwrap();
    let y = |id: &str| {
        let parent = if id.starts_with("forward") {
            "forward"
        } else {
            "reverse"
        };
        tree.entries[id].rect.y0 - tree.entries[parent].rect.y0
    };
    assert_eq!(
        ["forward-a", "forward-b", "forward-c"].map(y),
        [0.0, 10.0, 20.0]
    );
    assert_eq!(
        ["reverse-a", "reverse-b", "reverse-c"].map(y),
        [20.0, 10.0, 0.0]
    );
}

#[test]
fn grid_auto_flow_fills_columns_first_and_dense_backfills_holes() {
    let item = |id: &str, span: Option<&str>| {
        let mut style = json!({"height":20});
        if let Some(span) = span {
            style["gridColumn"] = json!(span);
        }
        node(id, "view", style, vec![])
    };
    let grid = |id: &str, flow: &str, columns: &str, items: Vec<Node>| {
        node(
            id,
            "view",
            json!({"display":"grid","columns":columns,"rows":"20px 20px","autoFlow":flow,
                "width":90}),
            items,
        )
    };
    let column = grid(
        "column",
        "column",
        "30px 30px",
        vec![item("c1", None), item("c2", None), item("c3", None)],
    );
    let holes = |id: &str, flow: &str| {
        grid(
            id,
            flow,
            "30px 30px 30px",
            vec![
                item(&format!("{id}1"), Some("span 2")),
                item(&format!("{id}2"), Some("span 2")),
                item(&format!("{id}3"), None),
            ],
        )
    };
    let mut tree = Tree::new(root(vec![
        column,
        holes("sparse", "row"),
        holes("dense", "dense"),
        holes("rowdense", "row dense"),
    ]));
    tree.compute(400.0, 400.0).unwrap();
    let at = |grid: &str, id: &str| {
        let (rect, grid) = (tree.entries[id].rect, tree.entries[grid].rect);
        (rect.x0 - grid.x0, rect.y0 - grid.y0)
    };
    assert_eq!(
        ["c1", "c2", "c3"].map(|id| at("column", id)),
        [(0.0, 0.0), (0.0, 20.0), (30.0, 0.0)]
    );
    assert_eq!(at("sparse", "sparse3"), (60.0, 20.0), "after the span");
    assert_eq!(at("dense", "dense3"), (60.0, 0.0), "into the hole");
    assert_eq!(at("rowdense", "rowdense3"), (60.0, 0.0));
}

#[test]
fn a_sticky_box_inside_a_stuck_one_moves_from_where_that_one_took_it() {
    let outer = node(
        "outer",
        "column",
        json!({"position":"sticky","top":0,"height":300,"shrink":0}),
        vec![
            node("gap", "view", json!({"height":100,"shrink":0}), vec![]),
            node(
                "inner",
                "view",
                json!({"position":"sticky","top":20,"height":20,"shrink":0}),
                vec![],
            ),
        ],
    );
    let filler = node("filler", "view", json!({"height":1000,"shrink":0}), vec![]);
    let mut tree = Tree::new(root(vec![node(
        "scroll",
        "scroll",
        json!({"width":200,"height":200,"shrink":0}),
        vec![outer, filler],
    )]));
    tree.compute(400.0, 400.0).unwrap();
    let view = tree.entries["scroll"].rect;
    // Chrome: the outer box sticks at the top; the inner one stays 100 px down it.
    for scroll in [0.0, 100.0, 150.0] {
        tree.scroll_to_2d("scroll", 0.0, scroll);
        tree.compute(400.0, 400.0).unwrap();
        let top = |id: &str| tree.visible_rect(id).unwrap().y0 - view.y0;
        assert_eq!((top("outer"), top("inner")), (0.0, 100.0), "at {scroll}");
    }
}

#[test]
fn positioned_boxes_after_a_sticky_one_stay_over_it_and_what_holds_it_stacks_as_before() {
    let header = pressable(
        "header",
        json!({"position":"sticky","top":0,"height":20,"shrink":0,"background":"#ff0000"}),
    );
    let mut content = vec![header];
    content.extend((0..10).map(|i| pressable(&format!("row{i}"), json!({"height":30,"shrink":0}))));
    // Laid out over the header once it sticks at a scroll of 50, and after it.
    content.push(pressable(
        "badge",
        json!({"position":"absolute","left":0,"top":50,"width":50,"height":20,
            "background":"#00ff00"}),
    ));
    let scroll = node(
        "scroll",
        "scroll",
        json!({"width":200,"height":100,"shrink":0}),
        content,
    );
    let overlay = pressable(
        "overlay",
        json!({"position":"absolute","left":150,"top":0,"width":50,"height":100,
            "background":"#0000ff"}),
    );
    let page = node(
        "page",
        "view",
        json!({"position":"relative","width":200,"height":100,"shrink":0}),
        vec![scroll, overlay],
    );
    let mut tree = Tree::new(root(vec![page]));
    tree.compute(400.0, 400.0).unwrap();
    tree.scroll_to_2d("scroll", 0.0, 50.0);
    tree.compute(400.0, 400.0).unwrap();
    let view = tree.entries["scroll"].rect;
    let hovered = |tree: &mut Tree, x: f64| {
        tree.pointer_move(view.x0 + x, view.y0 + 5.0);
        tree.hovered.clone()
    };
    assert_eq!(hovered(&mut tree, 100.0).as_deref(), Some("header"));
    assert_eq!(hovered(&mut tree, 10.0).as_deref(), Some("badge"));
    assert_eq!(hovered(&mut tree, 160.0).as_deref(), Some("overlay"));
    let colours = painted_colours(&mut tree);
    let last = |colour| colours.iter().rposition(|painted| *painted == colour);
    assert!(last(rgb(0, 255, 0)) > last(rgb(255, 0, 0)), "{colours:?}");
    assert!(last(rgb(0, 0, 255)) > last(rgb(0, 255, 0)), "{colours:?}");
}

#[test]
fn order_sets_which_overlapping_item_paints_over_and_takes_the_pointer_not_tab_order() {
    let a = pressable(
        "a",
        json!({"order":2,"width":100,"height":50,"margin":{"left":-50},"shrink":0,
            "background":"#ff0000"}),
    );
    let b = pressable(
        "b",
        json!({"order":1,"width":100,"height":50,"shrink":0,"background":"#0000ff"}),
    );
    let mut tree = Tree::new(root(vec![node(
        "row",
        "row",
        json!({"width":200,"height":50}),
        vec![a, b],
    )]));
    tree.compute(400.0, 400.0).unwrap();
    // b lays out first, at 0 to 100; a over it, from 50 to 150.
    let row = tree.entries["row"].rect;
    tree.pointer_move(row.x0 + 75.0, row.y0 + 25.0);
    assert_eq!(tree.hovered.as_deref(), Some("a"));
    let colours = painted_colours(&mut tree);
    let last = |colour| colours.iter().rposition(|painted| *painted == colour);
    assert!(last(rgb(255, 0, 0)) > last(rgb(0, 0, 255)), "{colours:?}");
    assert_eq!(tab_order(&mut tree), ["a", "b"]);
}

#[test]
fn a_copied_selection_leaves_out_what_visibility_hides() {
    let text = |id: &str, content: &str, hidden: bool| -> Node {
        let mut style = json!({"fontSize":14,"userSelect":"text","width":300});
        if hidden {
            style["visibility"] = json!("hidden");
        }
        serde_json::from_value(
            json!({"id":id,"kind":"text","text":content,"style":style,"children":[]}),
        )
        .unwrap()
    };
    let spans: Node = serde_json::from_value(json!({
        "id":"spans","kind":"text","text":"Hello secret world","children":[],
        "style":{"fontSize":14,"userSelect":"text","width":300},
        "runs":[{"start":6,"end":12,"style":{"visibility":"hidden"}}]
    }))
    .unwrap();
    let mut tree = Tree::new(root(vec![
        text("first", "First line", false),
        text("second", "Second line", true),
        text("third", "Third line", false),
        spans,
    ]));
    tree.compute(640.0, 480.0).unwrap();
    let drag = |tree: &mut Tree, from: &str, to: &str| {
        let (from, to) = (tree.entries[from].rect, tree.entries[to].rect);
        tree.pointer_move(from.x0 + 1.0, from.center().y);
        tree.pointer_down();
        tree.pointer_move(to.x1 - 1.0, to.center().y);
        tree.pointer_up();
        tree.selected_text()
    };
    assert_eq!(
        drag(&mut tree, "first", "third").as_deref(),
        Some("First line\nThird line")
    );
    assert_eq!(
        drag(&mut tree, "spans", "spans").as_deref(),
        Some("Hello  world")
    );
}

#[test]
fn visibility_turned_after_a_delay_of_no_duration_shows_through_the_delay() {
    let doc = |visibility: &str| {
        root(vec![node(
            "fade",
            "view",
            json!({"width":40,"height":40,"background":"#ff0000","visibility":visibility,
                "transition":{"visibility":{"duration":0,"delay":300}}}),
            vec![],
        )])
    };
    let mut tree = Tree::new(doc("visible"));
    tree.compute(400.0, 400.0).unwrap();
    let start = tree.motion_time_ms();
    tree.update(doc("hidden"));
    tree.compute(400.0, 400.0).unwrap();
    tree.advance_motion(start + 100.0);
    assert!(painted_colours(&mut tree).contains(&rgb(255, 0, 0)));
    tree.advance_motion(start + 400.0);
    assert!(!painted_colours(&mut tree).contains(&rgb(255, 0, 0)));
}

#[test]
fn flex_start_flips_under_wrap_reverse_and_start_does_not() {
    let item =
        |id: &str, height: u32| node(id, "view", json!({"width":120,"height":height}), vec![]);
    let lines = |id: &str, align_content: &str| {
        node(
            id,
            "row",
            json!({"width":300,"height":100,"wrap":"reverse","alignContent":align_content}),
            vec![
                item(&format!("{id}-a"), 20),
                item(&format!("{id}-b"), 20),
                item(&format!("{id}-c"), 20),
            ],
        )
    };
    let items = |id: &str, align: &str| {
        node(
            id,
            "row",
            json!({"width":300,"wrap":"reverse","align":align}),
            vec![
                node(
                    &format!("{id}-p"),
                    "view",
                    json!({"width":100,"height":30}),
                    vec![],
                ),
                node(
                    &format!("{id}-q"),
                    "view",
                    json!({"width":100,"height":10}),
                    vec![],
                ),
            ],
        )
    };
    let mut tree = Tree::new(root(vec![
        lines("flex-start", "flex-start"),
        lines("flex-end", "flex-end"),
        lines("center", "center"),
        lines("start", "start"),
        lines("end", "end"),
        items("items-flex-start", "flex-start"),
        items("items-start", "start"),
    ]));
    tree.compute(400.0, 800.0).unwrap();
    let y = |id: &str, parent: &str| tree.entries[id].rect.y0 - tree.entries[parent].rect.y0;
    // Chrome: flex-start and flex-end take the lines' cross start, the bottom; start and end
    // are not flex-relative and keep to the top and the bottom.
    for (id, ys) in [
        ("flex-start", [80.0, 80.0, 60.0]),
        ("flex-end", [20.0, 20.0, 0.0]),
        ("center", [50.0, 50.0, 30.0]),
        ("start", [20.0, 20.0, 0.0]),
        ("end", [80.0, 80.0, 60.0]),
    ] {
        assert_eq!(
            ["a", "b", "c"].map(|item| y(&format!("{id}-{item}"), id)),
            ys,
            "{id}"
        );
    }
    assert_eq!(
        y("items-flex-start-q", "items-flex-start"),
        20.0,
        "at the bottom of its line"
    );
    assert_eq!(
        y("items-start-q", "items-start"),
        0.0,
        "at the top of its line"
    );
}

#[test]
fn a_box_focused_under_a_sticky_header_scrolls_out_from_under_it() {
    let mut content = vec![node(
        "header",
        "view",
        json!({"position":"sticky","top":0,"height":30,"shrink":0}),
        vec![],
    )];
    content.extend((0..10).map(|i| pressable(&format!("row{i}"), json!({"height":30,"shrink":0}))));
    let mut tree = Tree::new(root(vec![node(
        "scroll",
        "scroll",
        json!({"width":200,"height":100,"shrink":0}),
        content,
    )]));
    tree.compute(400.0, 400.0).unwrap();
    // Row 3, laid out at 120, lies under the header stuck at the top of a scroll of 120.
    tree.scroll_to_2d("scroll", 0.0, 120.0);
    tree.compute(400.0, 400.0).unwrap();
    tree.focus("row3");
    tree.compute(400.0, 400.0).unwrap();
    let (row, header) = (
        tree.visible_rect("row3").unwrap(),
        tree.visible_rect("header").unwrap(),
    );
    assert!(row.y0 >= header.y1, "row {row:?}, header {header:?}");
    assert!(row.y1 <= tree.entries["scroll"].rect.y1);
}
