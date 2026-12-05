//! Whole layouts that leave far subtrees out (`Tree::defer_offscreen_subtrees`) come out as a
//! whole layout laying everything out would, whatever happens before those subtrees lay out.
use super::*;

fn text(id: &str, style: serde_json::Value, label: &str) -> Node {
    let mut t = node(id, "text", style, vec![]);
    t.text = label.into();
    t
}

/// 200 rows of fixed height in a column that clips (the rows may be left out) or not.
fn fixed_rows(status: &str, clipped: bool) -> Node {
    let rows: Vec<Node> = (0..200)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "row",
                json!({"width":"100%","height":40,"shrink":0}),
                vec![
                    node(
                        &format!("left-{index}"),
                        "view",
                        json!({"width":30,"height":10}),
                        vec![],
                    ),
                    node(
                        &format!("fill-{index}"),
                        "view",
                        json!({"flex":1,"height":10}),
                        vec![],
                    ),
                ],
            )
        })
        .collect();
    let mut status = text("status", json!({"fontSize":14}), status);
    status.report_size = true;
    let column = if clipped {
        json!({"overflow":"hidden","shrink":0})
    } else {
        json!({})
    };
    let list = node(
        "list",
        "scroll",
        json!({"flex":1,"minHeight":0}),
        vec![node("rows", "column", column, rows)],
    );
    root(vec![status, list])
}

fn frame(tree: &mut Tree, width: f32) {
    tree.defer_offscreen = true;
    tree.compute(width, 300.0).unwrap();
    tree.defer_offscreen = false;
}

fn resized(tree: &mut Tree) {
    tree.compute(400.0, 300.0).unwrap();
    tree.dirty.layout = true;
    tree.dirty.full = true;
    frame(tree, 600.0);
}

fn fill(tree: &Tree, index: usize) -> f64 {
    tree.entries[&format!("fill-{index}")].rect.width()
}

#[test]
fn a_resize_leaves_far_rows_out_only_where_they_cannot_change_anything_outside() {
    let mut tree = Tree::new(fixed_rows("x", true));
    resized(&mut tree);
    assert_eq!(
        fill(&tree, 0),
        570.0,
        "a row on screen is laid out at the new width"
    );
    assert_eq!(
        fill(&tree, 150),
        370.0,
        "a far row in a clipping column waits"
    );
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-150")));
    // What overflows rows of a column that does not clip reaches the scroll area's extent.
    let mut tree = Tree::new(fixed_rows("x", false));
    resized(&mut tree);
    assert!(tree.deferred_subtrees.is_empty());
    assert_eq!(fill(&tree, 150), 570.0);
}

#[test]
fn a_row_left_out_lays_out_once_a_change_and_a_scroll_bring_it_near() {
    let mut tree = Tree::new(fixed_rows("Rows 0-7", true));
    resized(&mut tree);
    tree.scroll_to_2d("list", 0.0, 150.0 * 40.0 - 100.0);
    tree.patch(vec![text("status", json!({"fontSize":14}), "Rows 147-154")])
        .unwrap();
    frame(&mut tree, 600.0);
    assert_eq!(
        fill(&tree, 150),
        570.0,
        "near now: laid out before it paints"
    );
    tree.finish_deferred_subtrees(std::time::Duration::MAX)
        .unwrap();
    tree.compute(600.0, 300.0).unwrap();
    assert_eq!(fill(&tree, 150), 570.0);
    // A whole layout after rows were left out recomputes them (no layout kept from then).
    tree.dirty.layout = true;
    tree.dirty.full = true;
    tree.compute(600.0, 300.0).unwrap();
    assert_eq!(fill(&tree, 199), 570.0);
}

#[test]
fn a_scroll_to_lays_out_the_rows_it_brings_into_view() {
    let mut tree = Tree::new(fixed_rows("x", true));
    resized(&mut tree);
    tree.request_scroll_to("list", None, Some(150.0 * 40.0 - 100.0), false)
        .unwrap();
    frame(&mut tree, 600.0);
    assert_eq!(fill(&tree, 150), 570.0);
}

#[test]
fn a_live_update_while_scrolling_lays_out_the_rows_now_near() {
    let rows: Vec<Node> = (0..200)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "row",
                json!({"width":"100%","height":40,"shrink":0}),
                vec![
                    node(
                        &format!("left-{index}"),
                        "view",
                        json!({"width":30,"height":10}),
                        vec![],
                    ),
                    node(
                        &format!("fill-{index}"),
                        "view",
                        json!({"flex":1,"height":10}),
                        vec![],
                    ),
                ],
            )
        })
        .collect();
    let counter = |label: &str| text("counter", json!({"fontSize":14}), label);
    let bar = node(
        "bar",
        "row",
        json!({"height":30,"shrink":0}),
        vec![counter("1")],
    );
    let list = node(
        "list",
        "scroll",
        json!({"flex":1,"minHeight":0}),
        vec![node(
            "rows",
            "column",
            json!({"overflow":"hidden","shrink":0}),
            rows,
        )],
    );
    let mut tree = Tree::new(root(vec![bar, list]));
    resized(&mut tree);
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-150")));
    tree.scroll_to_2d("list", 0.0, 150.0 * 40.0 - 100.0);
    tree.patch(vec![counter("22")]).unwrap();
    frame(&mut tree, 600.0);
    assert_eq!(fill(&tree, 150), 570.0);
}

fn auto_rows(long: Option<usize>) -> Node {
    let rows: Vec<Node> = (0..200)
        .map(|index| {
            let label = if long == Some(index) {
                "word ".repeat(200)
            } else {
                format!("Row {index}")
            };
            node(
                &format!("row-{index}"),
                "row",
                json!({"direction":"row","shrink":0}),
                vec![text(
                    &format!("t{index}"),
                    json!({"flex":1,"fontSize":14}),
                    &label,
                )],
            )
        })
        .collect();
    let list = node(
        "list",
        "scroll",
        json!({"flex":1,"minHeight":0}),
        vec![node(
            "rows",
            "column",
            json!({"direction":"column","overflow":"hidden","shrink":0}),
            rows,
        )],
    );
    root(vec![list])
}

#[test]
fn a_row_sized_by_its_content_changing_while_left_out_comes_out_as_a_whole_layout() {
    let mut tree = Tree::new(auto_rows(None));
    resized(&mut tree);
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-150")));
    tree.patch(vec![text(
        "t150",
        json!({"flex":1,"fontSize":14}),
        &"word ".repeat(200),
    )])
    .unwrap();
    frame(&mut tree, 600.0);
    tree.finish_deferred_subtrees(std::time::Duration::MAX)
        .unwrap();
    frame(&mut tree, 600.0);
    let mut whole = Tree::new(auto_rows(Some(150)));
    whole.compute(600.0, 300.0).unwrap();
    let h = |t: &Tree, id: &str| (t.entries[id].rect.height(), t.entries[id].rect.y0);
    assert_eq!(h(&tree, "row-150"), h(&whole, "row-150"));
    assert_eq!(h(&tree, "row-151"), h(&whole, "row-151"));
    assert_eq!(
        tree.entries["list"].scroll_max,
        whole.entries["list"].scroll_max
    );
}

fn overflow_rows() -> Node {
    let rows: Vec<Node> = (0..200)
        .map(|index| {
            let wide = if index == 180 { 2000 } else { 100 };
            node(
                &format!("row-{index}"),
                "row",
                json!({"direction":"row","height":24,"shrink":0}),
                vec![node(
                    &format!("w{index}"),
                    "view",
                    json!({"width":wide,"height":10,"shrink":0}),
                    vec![],
                )],
            )
        })
        .collect();
    let mut list = node(
        "list",
        "scroll",
        json!({"flex":1,"minHeight":0}),
        vec![node("rows", "column", json!({"direction":"column"}), rows)],
    );
    list.scroll_orientation = "both".into();
    root(vec![list])
}

#[test]
fn what_a_far_row_overflows_still_reaches_the_scroll_extent() {
    let mut tree = Tree::new(overflow_rows());
    tree.compute(400.0, 300.0).unwrap();
    tree.dirty.layout = true;
    tree.dirty.full = true;
    frame(&mut tree, 600.0);
    let mut whole = Tree::new(overflow_rows());
    whole.compute(600.0, 300.0).unwrap();
    assert_eq!(
        tree.entries["list"].scroll_max_x,
        whole.entries["list"].scroll_max_x
    );
}

/// A list scrolling one axis inside an app shell that clips both: the last row's content
/// reaches 276 px below it.
fn shell_list() -> Node {
    let rows: Vec<Node> = (0..200)
        .map(|index| {
            let tall = if index == 199 { 300 } else { 10 };
            node(
                &format!("row-{index}"),
                "row",
                json!({"direction":"row","height":24,"shrink":0}),
                vec![node(
                    &format!("c{index}"),
                    "view",
                    json!({"width":50,"height":tall,"shrink":0}),
                    vec![],
                )],
            )
        })
        .collect();
    let list = node(
        "list",
        "scroll",
        json!({"flex":1,"minHeight":0}),
        vec![node(
            "rows",
            "column",
            json!({"direction":"column","shrink":0}),
            rows,
        )],
    );
    root(vec![node(
        "shell",
        "column",
        json!({"direction":"column","flex":1,"overflow":"hidden"}),
        vec![list],
    )])
}

#[test]
fn a_list_scrolling_one_axis_inside_a_clipping_shell_keeps_its_extent() {
    let mut tree = Tree::new(shell_list());
    resized(&mut tree);
    let mut whole = Tree::new(shell_list());
    whole.compute(600.0, 300.0).unwrap();
    assert_eq!(
        tree.entries["list"].scroll_max,
        whole.entries["list"].scroll_max
    );
}

/// A label lined up by baseline with a clipping list whose first row lies far away.
fn baseline_list() -> Node {
    let rows: Vec<Node> = (0..200)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "row",
                json!({"direction":"row","height":40,"shrink":0,"align":"end"}),
                vec![text(
                    &format!("t{index}"),
                    json!({"fontSize":14}),
                    &format!("Row {index}"),
                )],
            )
        })
        .collect();
    let p = node(
        "p",
        "column",
        json!({"direction":"column","overflow":"hidden","shrink":0,"width":300}),
        rows,
    );
    let g = node(
        "g",
        "row",
        json!({"direction":"row","align":"baseline","shrink":0}),
        vec![text("label", json!({"fontSize":20}), "Label"), p],
    );
    root(vec![node(
        "list",
        "scroll",
        json!({"flex":1,"minHeight":0}),
        vec![node(
            "content",
            "column",
            json!({"direction":"column","shrink":0}),
            vec![g],
        )],
    )])
}

#[test]
fn a_baseline_read_from_a_far_first_row_comes_out_as_a_whole_layout() {
    let mut tree = Tree::new(baseline_list());
    tree.compute(400.0, 300.0).unwrap();
    tree.scroll_to_2d("list", 0.0, 150.0 * 40.0);
    tree.compute(400.0, 300.0).unwrap();
    tree.dirty.layout = true;
    tree.dirty.full = true;
    frame(&mut tree, 600.0);
    let mut whole = Tree::new(baseline_list());
    whole.compute(600.0, 300.0).unwrap();
    assert_eq!(tree.entries["label"].rect, whole.entries["label"].rect);
}

fn add_to_row_150() -> Vec<TreeMutation> {
    vec![
        TreeMutation::Create {
            node: Box::new(node(
                "new-150",
                "view",
                json!({"width":20,"height":10}),
                vec![],
            )),
        },
        TreeMutation::Children {
            id: "row-150".into(),
            children: vec!["left-150".into(), "fill-150".into(), "new-150".into()],
        },
    ]
}

#[test]
fn a_node_created_in_a_row_left_out_lays_out_when_the_idle_work_finishes_it() {
    let mut tree = Tree::new(fixed_rows("x", true));
    resized(&mut tree);
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-150")));
    tree.mutate(add_to_row_150()).unwrap();
    tree.finish_deferred_subtrees(std::time::Duration::MAX)
        .unwrap();
    tree.compute(600.0, 300.0).unwrap();
    let mut whole = Tree::new(fixed_rows("x", true));
    whole.compute(600.0, 300.0).unwrap();
    whole.mutate(add_to_row_150()).unwrap();
    whole.compute(600.0, 300.0).unwrap();
    assert_eq!(tree.entries["new-150"].rect, whole.entries["new-150"].rect);
    assert_eq!(
        tree.entries["fill-150"].rect,
        whole.entries["fill-150"].rect
    );
}

/// Rows whose texts may wait offscreen (`defer_offscreen_texts`), each beside a box.
fn boundary_rows() -> Node {
    let rows: Vec<Node> = (0..60)
        .map(|i| {
            node(
                &format!("r{i}"),
                "row",
                json!({"direction":"row","align":"center","gap":12,"height":36,"shrink":0}),
                vec![
                    text(
                        &format!("t{i}"),
                        json!({"flex":1,"fontSize":14}),
                        &format!("Record {i}"),
                    ),
                    node(
                        &format!("box{i}"),
                        "view",
                        json!({"width":20,"height":20,"shrink":0}),
                        vec![node(
                            &format!("dot{i}"),
                            "view",
                            json!({"width":5,"height":5}),
                            vec![],
                        )],
                    ),
                ],
            )
        })
        .collect();
    let column = node("c", "column", json!({"direction":"column"}), rows);
    let scroll = node("s", "scroll", json!({"flex":1,"minHeight":0}), vec![column]);
    root(vec![node(
        "main",
        "column",
        json!({"direction":"column","flex":1}),
        vec![scroll],
    )])
}

fn add_to_box_50() -> Vec<TreeMutation> {
    vec![
        TreeMutation::Create {
            node: Box::new(node("x", "view", json!({"width":5,"height":5}), vec![])),
        },
        TreeMutation::Children {
            id: "box50".into(),
            children: vec!["dot50".into(), "x".into()],
        },
    ]
}

#[test]
fn a_node_created_beside_a_text_left_offscreen_lays_out_with_it() {
    let changed = || text("t50", json!({"flex":1,"fontSize":14}), "Changed 50");
    let mut tree = Tree::new(boundary_rows());
    tree.compute(400.0, 300.0).unwrap();
    tree.scene(1.0);
    tree.patch(vec![changed()]).unwrap();
    frame(&mut tree, 400.0);
    assert!(
        !tree.deferred_boundaries.is_empty(),
        "the far text change waits offscreen"
    );
    tree.mutate(add_to_box_50()).unwrap();
    tree.compute(400.0, 300.0).unwrap();
    let mut whole = Tree::new(boundary_rows());
    whole.compute(400.0, 300.0).unwrap();
    whole.patch(vec![changed()]).unwrap();
    whole.mutate(add_to_box_50()).unwrap();
    whole.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.entries["x"].rect, whole.entries["x"].rect);
}

#[test]
fn whole_layouts_in_a_row_lay_far_rows_out_within_a_bound() {
    let mut tree = Tree::new(fixed_rows("x", true));
    resized(&mut tree);
    assert!(!tree.deferred_subtrees.is_empty());
    // A resize going on past the bound: one whole layout lays everything out.
    std::thread::sleep(std::time::Duration::from_millis(520));
    tree.dirty.layout = true;
    tree.dirty.full = true;
    frame(&mut tree, 500.0);
    assert!(tree.deferred_subtrees.is_empty());
    assert_eq!(fill(&tree, 199), 470.0);
}

#[test]
fn focusing_into_a_far_row_lays_it_out_before_revealing_it() {
    let rows: Vec<Node> = (0..200)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "row",
                json!({"width":"100%","height":40,"shrink":0}),
                vec![
                    node(
                        &format!("left-{index}"),
                        "pressable",
                        json!({"width":30,"height":10}),
                        vec![],
                    ),
                    node(
                        &format!("fill-{index}"),
                        "view",
                        json!({"flex":1,"height":10}),
                        vec![],
                    ),
                ],
            )
        })
        .collect();
    let list = node(
        "list",
        "scroll",
        json!({"flex":1,"minHeight":0}),
        vec![node(
            "rows",
            "column",
            json!({"overflow":"hidden","shrink":0}),
            rows,
        )],
    );
    let mut tree = Tree::new(root(vec![list]));
    resized(&mut tree);
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-150")));
    tree.focus("left-150");
    assert!(!tree.deferred_subtrees.contains(&tree.key_of("row-150")));
    assert_eq!(fill(&tree, 150), 570.0, "its box is the laid out one");
}

fn card(badge: &str) -> Node {
    let content = text("content", json!({"fontSize":14}), "Hello");
    let bar = node("bar", "view", json!({"width":10,"height":"50%"}), vec![]);
    let badge = text(
        "badge",
        json!({"position":"absolute","top":0,"right":0,"fontSize":10}),
        badge,
    );
    let card = node(
        "card",
        "column",
        json!({"direction":"column","width":200,"padding":10}),
        vec![content, bar, badge],
    );
    root(vec![node(
        "strip",
        "row",
        json!({"direction":"row","align":"start","flex":1}),
        vec![card],
    )])
}

#[test]
fn an_absolute_box_changing_beside_shares_of_its_parent_lays_out_as_a_whole() {
    let mut tree = Tree::new(card("1"));
    tree.compute(400.0, 300.0).unwrap();
    tree.patch(vec![text(
        "badge",
        json!({"position":"absolute","top":0,"right":0,"fontSize":10}),
        "22",
    )])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    let mut whole = Tree::new(card("22"));
    whole.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.entries["bar"].rect, whole.entries["bar"].rect);
}

fn badge_card(label: &str) -> Node {
    let content = text("content", json!({"fontSize":14}), "Card");
    let label = text(
        "label",
        json!({"position":"absolute","left":150,"top":0,"fontSize":14}),
        label,
    );
    let card = node(
        "card",
        "column",
        json!({"direction":"column","width":200,"shrink":0}),
        vec![content, label],
    );
    let mut hs = node(
        "hs",
        "scroll",
        json!({"width":250,"height":100,"direction":"row"}),
        vec![card],
    );
    hs.scroll_orientation = "horizontal".into();
    root(vec![hs])
}

#[test]
fn an_absolute_box_shrinking_back_inside_its_parent_shrinks_the_scroll_extent() {
    let long = "Supercalifragilisticexpialidocious";
    let mut tree = Tree::new(badge_card(long));
    tree.compute(400.0, 300.0).unwrap();
    tree.patch(vec![text(
        "label",
        json!({"position":"absolute","left":150,"top":0,"fontSize":14}),
        "ab",
    )])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    let mut whole = Tree::new(badge_card("ab"));
    whole.compute(400.0, 300.0).unwrap();
    assert_eq!(
        tree.entries["hs"].scroll_max_x,
        whole.entries["hs"].scroll_max_x
    );
}
