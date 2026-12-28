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

/// A clipping column of `count` rows under a bar; each row is a fixed one (`fixed`) or sized
/// by a text, and row 150 holds a long text.
fn mounted_rows(count: usize, fixed: bool) -> Node {
    let rows: Vec<Node> = (0..count)
        .map(|index| {
            let label = if index == 150 {
                "word ".repeat(200)
            } else {
                format!("Row {index}")
            };
            let style = if fixed {
                json!({"width":"100%","height":40,"shrink":0})
            } else {
                json!({"direction":"row","shrink":0})
            };
            node(
                &format!("row-{index}"),
                "row",
                style,
                vec![
                    node(
                        &format!("left-{index}"),
                        "view",
                        json!({"width":30,"height":10}),
                        vec![],
                    ),
                    text(
                        &format!("t{index}"),
                        json!({"flex":1,"fontSize":14}),
                        &label,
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
            json!({"direction":"column","overflow":"hidden","shrink":0}),
            rows,
        )],
    );
    root(vec![list])
}

fn mounted_after_a_layout(fixed: bool) -> Tree {
    let mut tree = Tree::new(mounted_rows(0, fixed));
    frame(&mut tree, 600.0);
    tree.update(mounted_rows(200, fixed));
    frame(&mut tree, 600.0);
    tree
}

fn assert_laid_out_as_a_whole(tree: &Tree, whole: &Tree, ids: impl Iterator<Item = String>) {
    for id in ids {
        assert_eq!(tree.entries[&id].rect, whole.entries[&id].rect, "{id}");
    }
}

#[test]
fn rows_mounted_at_once_lay_out_near_the_window_and_the_rest_comes_out_as_a_whole_layout() {
    for fixed in [true, false] {
        let mut tree = mounted_after_a_layout(fixed);
        // A row sized by its content would be measured again by every whole layout while left out.
        assert_eq!(
            tree.deferred_subtrees.contains(&tree.key_of("row-150")),
            fixed
        );
        assert!(!tree.deferred_subtrees.contains(&tree.key_of("row-0")));
        let mut whole = Tree::new(mounted_rows(200, fixed));
        whole.compute(600.0, 300.0).unwrap();
        // What shows, every row's box and the scroll extent are a whole layout's already.
        assert_laid_out_as_a_whole(
            &tree,
            &whole,
            (0..10).flat_map(|i| [format!("left-{i}"), format!("t{i}")]),
        );
        assert_laid_out_as_a_whole(&tree, &whole, (0..200).map(|i| format!("row-{i}")));
        assert_eq!(
            tree.entries["list"].scroll_max,
            whole.entries["list"].scroll_max
        );
        tree.finish_deferred_subtrees(std::time::Duration::MAX)
            .unwrap();
        assert_laid_out_as_a_whole(
            &tree,
            &whole,
            (0..200).flat_map(|i| [format!("left-{i}"), format!("t{i}")]),
        );
    }
}

/// Every box with its bounds, exactly, and the subtrees left out in the order the idle work
/// takes them.
fn placed(tree: &Tree) -> (Vec<String>, Vec<String>) {
    let mut boxes: Vec<String> = tree
        .entries
        .iter()
        .map(|(id, entry)| format!("{id} {:?} {:?}", entry.rect, entry.bounds))
        .collect();
    boxes.sort();
    let left_out: Vec<String> = tree
        .deferred_subtrees
        .iter()
        .map(|&key| tree.entries.id(key).to_string())
        .collect();
    (boxes, left_out)
}

#[test]
fn rows_brought_near_together_are_placed_as_each_alone_would_be() {
    let mut trees = [false, true].map(|alone| {
        let mut tree = Tree::new(mounted_rows(0, true));
        tree.placement_batches_off = alone;
        frame(&mut tree, 600.0);
        tree.update(mounted_rows(200, true));
        frame(&mut tree, 600.0);
        tree
    });
    assert_eq!(placed(&trees[0]), placed(&trees[1]), "near the window");
    for tree in &mut trees {
        let _ = tree.scroll_to_2d("list", 0.0, 100.0 * 40.0);
        frame(tree, 600.0);
    }
    assert!(!trees[0].deferred_subtrees.is_empty());
    assert_eq!(placed(&trees[0]), placed(&trees[1]), "brought near");
}

#[test]
fn a_scroll_to_rows_mounted_far_away_lays_them_out_before_they_show() {
    let mut tree = mounted_after_a_layout(true);
    tree.request_scroll_to("list", None, Some(150.0 * 40.0 - 100.0), false)
        .unwrap();
    frame(&mut tree, 600.0);
    let mut whole = Tree::new(mounted_rows(200, true));
    whole.compute(600.0, 300.0).unwrap();
    assert_laid_out_as_a_whole(&tree, &whole, ["t150".to_string()].into_iter());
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

/// `mounted_rows` with a search highlight for "Row" over the rows, or none.
fn highlighted_rows(count: usize, highlight: bool) -> Node {
    let mut doc = mounted_rows(count, true);
    if highlight {
        doc.children[0].children[0].extra_mut().highlight =
            Some(serde_json::from_value(json!({"query":"Row"})).unwrap());
    }
    doc
}

fn match_count(tree: &mut Tree) -> Option<serde_json::Value> {
    tree.take_layout_events()
        .iter()
        .rfind(|event| event["type"] == "highlight")
        .map(|event| event["matchCount"].clone())
}

#[test]
fn a_search_highlight_counts_the_matches_of_rows_mounted_far_away() {
    let mut whole = Tree::new(highlighted_rows(200, true));
    whole.compute(600.0, 300.0).unwrap();
    let expected = match_count(&mut whole);
    assert_eq!(expected, Some(json!(199)), "row 150 holds no 'Row'");
    // Mounted under the highlight.
    let mut tree = Tree::new(highlighted_rows(0, true));
    frame(&mut tree, 600.0);
    tree.take_layout_events();
    tree.update(highlighted_rows(200, true));
    frame(&mut tree, 600.0);
    assert_eq!(match_count(&mut tree), expected);
    // Mounted first, highlighted after.
    let mut tree = Tree::new(highlighted_rows(0, false));
    frame(&mut tree, 600.0);
    tree.update(highlighted_rows(200, false));
    frame(&mut tree, 600.0);
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-150")));
    tree.take_layout_events();
    tree.update(highlighted_rows(200, true));
    frame(&mut tree, 600.0);
    assert_eq!(match_count(&mut tree), expected);
}

/// The texts a mount measures (rows sized by their texts) are shaped with the rest, on the
/// shaping workers, not one by one as the layout measures them.
#[test]
fn the_texts_a_mount_measures_are_shaped_before_its_layout() {
    for fixed in [false, true] {
        let tree = mounted_after_a_layout(fixed);
        assert_eq!(tree.text.shaped_when_measured, 0, "fixed: {fixed}");
    }
}

/// `mounted_rows` (fixed) with a search highlight for "Row" on every row's text, or none.
fn rows_with_highlighted_texts(count: usize, highlight: bool) -> Node {
    let mut doc = mounted_rows(count, true);
    if highlight {
        for row in &mut doc.children[0].children[0].children {
            row.children[1].extra_mut().highlight =
                Some(serde_json::from_value(json!({"query":"Row"})).unwrap());
        }
    }
    doc
}

fn match_counts(tree: &mut Tree) -> std::collections::BTreeMap<String, serde_json::Value> {
    tree.take_layout_events()
        .into_iter()
        .filter(|event| event["type"] == "highlight")
        .map(|event| {
            (
                event["id"].as_str().unwrap().to_owned(),
                event["matchCount"].clone(),
            )
        })
        .collect()
}

// A highlight on a text inside a far row went unseen: the row was left out and its text,
// never laid out, counted no match.
#[test]
fn a_search_highlight_inside_rows_mounted_far_away_counts_their_matches() {
    let mut whole = Tree::new(rows_with_highlighted_texts(200, true));
    whole.compute(600.0, 300.0).unwrap();
    let expected = match_counts(&mut whole);
    assert_eq!(expected["t199"], json!(1));
    // Mounted with the highlights.
    let mut tree = Tree::new(rows_with_highlighted_texts(0, true));
    frame(&mut tree, 600.0);
    tree.update(rows_with_highlighted_texts(200, true));
    frame(&mut tree, 600.0);
    assert_eq!(match_counts(&mut tree), expected);
    // Mounted first, highlighted after.
    let mut tree = Tree::new(rows_with_highlighted_texts(0, false));
    frame(&mut tree, 600.0);
    tree.update(rows_with_highlighted_texts(200, false));
    frame(&mut tree, 600.0);
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-199")));
    tree.take_layout_events();
    tree.update(rows_with_highlighted_texts(200, true));
    frame(&mut tree, 600.0);
    assert_eq!(match_counts(&mut tree), expected);
}

#[test]
fn an_update_long_after_a_mount_leaves_its_far_rows_to_the_idle_work() {
    let mut tree = mounted_after_a_layout(true);
    std::thread::sleep(std::time::Duration::from_millis(520));
    tree.update(highlighted_rows(201, false));
    frame(&mut tree, 600.0);
    assert!(
        tree.deferred_subtrees.contains(&tree.key_of("row-150")),
        "no catch-up on a frame after input"
    );
    tree.finish_deferred_subtrees(std::time::Duration::MAX)
        .unwrap();
    let mut whole = Tree::new(highlighted_rows(201, false));
    whole.compute(600.0, 300.0).unwrap();
    assert_laid_out_as_a_whole(
        &tree,
        &whole,
        (0..201).flat_map(|i| [format!("row-{i}"), format!("t{i}")]),
    );
}

#[test]
fn a_pointer_after_a_scroll_finds_the_rows_the_scroll_brought_near() {
    let rows = |count: usize| {
        let rows: Vec<Node> = (0..count)
            .map(|index| {
                node(
                    &format!("row-{index}"),
                    "row",
                    json!({"width":"100%","height":40,"shrink":0}),
                    vec![node(
                        &format!("left-{index}"),
                        "pressable",
                        json!({"width":30,"height":10}),
                        vec![],
                    )],
                )
            })
            .collect();
        root(vec![node(
            "list",
            "scroll",
            json!({"flex":1,"minHeight":0}),
            vec![node(
                "rows",
                "column",
                json!({"overflow":"hidden","shrink":0}),
                rows,
            )],
        )])
    };
    let mut tree = Tree::new(rows(0));
    frame(&mut tree, 600.0);
    tree.update(rows(200));
    frame(&mut tree, 600.0);
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-150")));
    // No layout between the scroll and the pointer.
    tree.scroll_to_2d("list", 0.0, 150.0 * 40.0 - 100.0);
    tree.pointer_move(15.0, 105.0);
    assert_eq!(tree.hovered.as_deref(), Some("left-150"));
}

/// A dashboard: a bar with a search field of fixed size and a strip scrolling sideways with a
/// note field, above 200 rows, in a column whose width no fixed size gives (no box around the
/// fields lays out on its own).
fn fields_above_rows(search: &str, note: &str) -> Node {
    let field = |id: &str, value: &str| {
        let mut field = node(
            id,
            "input",
            json!({"width":120,"height":30,"minHeight":30,"fontSize":14}),
            vec![],
        );
        field.extra_mut().value = Some(value.into());
        field
    };
    let rows: Vec<Node> = (0..200)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "row",
                json!({"width":"100%","height":40,"shrink":0}),
                vec![text(
                    &format!("label-{index}"),
                    json!({"fontSize":14}),
                    &format!("Row {index}"),
                )],
            )
        })
        .collect();
    let mut strip = node(
        "strip",
        "scroll",
        json!({"height":40,"shrink":0,"direction":"row"}),
        vec![
            node(
                "spacer",
                "view",
                json!({"width":400,"height":10,"shrink":0}),
                vec![],
            ),
            field("note", note),
        ],
    );
    strip.scroll_orientation = "horizontal".into();
    root(vec![node(
        "frame",
        "row",
        json!({"flex":1}),
        vec![
            node("side", "column", json!({"width":40,"shrink":0}), vec![]),
            node(
                "main",
                "column",
                json!({"flex":1,"minWidth":0}),
                vec![
                    node(
                        "bar",
                        "row",
                        json!({"height":40,"shrink":0,"align":"start"}),
                        vec![
                            text(
                                "title",
                                json!({"flex":1,"minWidth":0,"fontSize":16}),
                                "Orders",
                            ),
                            field("search", search),
                        ],
                    ),
                    strip,
                    node(
                        "list",
                        "scroll",
                        json!({"flex":1,"minHeight":0}),
                        vec![node(
                            "rows",
                            "column",
                            json!({"overflow":"hidden","shrink":0}),
                            rows,
                        )],
                    ),
                ],
            ),
        ],
    )])
}

fn boxes(tree: &Tree) -> Vec<String> {
    let mut ids: Vec<&String> = tree.entries.keys().collect();
    ids.sort();
    ids.into_iter()
        .map(|id| {
            let entry = &tree.entries[id];
            format!(
                "{id} {:?} {} {}",
                entry.rect, entry.scroll_max_x, entry.scroll_max
            )
        })
        .collect()
}

// A field laid out alone left a box aligned by baseline above its parent where the field's old
// baseline put it.
#[test]
fn a_keystroke_moving_a_fields_baseline_moves_the_boxes_aligned_by_it_above() {
    for shift in [6.0, -6.0] {
        let mut field = node(
            "f",
            "textarea",
            json!({"width":120,"height":40,"minWidth":120,"fontSize":14}),
            vec![],
        );
        field.extra_mut().value = Some("x2".into());
        field.extra_mut().runs = crate::protocol::runs_from_json(
            json!([{"start":1,"end":2,"style":{"baselineShift":shift}}]),
        );
        let doc = root(vec![node(
            "p",
            "row",
            json!({"align":"baseline","height":100}),
            vec![
                node("r", "row", json!({"width":200,"height":60}), vec![field]),
                text("label", json!({"fontSize":30}), "Label"),
            ],
        )]);
        let mut tree = Tree::new(doc.clone());
        let mut whole = Tree::new(doc);
        for tree in [&mut tree, &mut whole] {
            tree.compute(600.0, 300.0).unwrap();
            let _ = tree.focus("f");
            let _ = tree.key("End");
            tree.compute(600.0, 300.0).unwrap();
            let _ = tree.key("Backspace");
        }
        whole.dirty.full = true;
        tree.compute(600.0, 300.0).unwrap();
        whole.compute(600.0, 300.0).unwrap();
        for id in ["p", "r", "f", "label"] {
            assert_eq!(
                tree.entries[id].rect, whole.entries[id].rect,
                "shift {shift}: {id}"
            );
        }
    }
}

#[test]
fn a_keystroke_in_a_field_of_fixed_size_leaves_the_rows_laid_out() {
    let mut tree = Tree::new(fields_above_rows("", ""));
    frame(&mut tree, 600.0);
    let _ = tree.focus("search");
    tree.type_text("z");
    frame(&mut tree, 600.0);
    assert!(
        tree.deferred_subtrees.is_empty(),
        "no row laid out before is left out again"
    );
    let mut whole = Tree::new(fields_above_rows("z", ""));
    whole.compute(600.0, 300.0).unwrap();
    assert_eq!(boxes(&tree), boxes(&whole));
    // Text past the field's box widens what the strip scrolls.
    let note = "w".repeat(40);
    let _ = tree.focus("note");
    tree.type_text(&note);
    frame(&mut tree, 600.0);
    tree.finish_deferred_subtrees(std::time::Duration::MAX)
        .unwrap();
    let mut whole = Tree::new(fields_above_rows("z", &note));
    whole.compute(600.0, 300.0).unwrap();
    assert_eq!(boxes(&tree), boxes(&whole));
    assert!(tree.entries["strip"].scroll_max_x > 0.0);
}

/// `fields_above_rows` under a size report at the root, beside a variable virtual list.
fn reporting_fields_above_rows(search: &str, note: &str) -> Node {
    let mut doc = fields_above_rows(search, note);
    let mut status = text("status", json!({"fontSize":14}), "Status");
    status.report_size = true;
    doc.children.insert(0, status);
    let keys = ["a", "b", "c"];
    let rows = keys
        .iter()
        .map(|key| {
            node(
                &format!("v-{key}"),
                "row",
                json!({"height":40,"shrink":0}),
                vec![text(&format!("vt-{key}"), json!({"fontSize":14}), key)],
            )
        })
        .collect();
    let mut virtual_list = node(
        "virtual",
        "scroll",
        json!({"height":60,"shrink":0}),
        vec![node("virtual-content", "column", json!({}), rows)],
    );
    virtual_list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":20})).unwrap());
    virtual_list.extra_mut().virtual_list = Some(
        serde_json::from_value(json!({
            "estimatedItemHeight":40,
            "itemCount":3,
            "windowStart":0,
            "windowEnd":3,
            "renderedKeys":keys.map(|key| format!("s:{key}"))
        }))
        .unwrap(),
    );
    doc.children.push(virtual_list);
    doc
}

#[test]
fn a_keystroke_in_a_tree_reporting_sizes_comes_out_as_a_whole_layout() {
    let mut tree = Tree::new(reporting_fields_above_rows("", ""));
    frame(&mut tree, 600.0);
    let _ = tree.focus("search");
    tree.type_text("z");
    frame(&mut tree, 600.0);
    tree.finish_deferred_subtrees(std::time::Duration::MAX)
        .unwrap();
    let mut whole = Tree::new(reporting_fields_above_rows("z", ""));
    whole.compute(600.0, 300.0).unwrap();
    assert_eq!(boxes(&tree), boxes(&whole));
    let note = "w".repeat(40);
    let _ = tree.focus("note");
    tree.type_text(&note);
    frame(&mut tree, 600.0);
    tree.finish_deferred_subtrees(std::time::Duration::MAX)
        .unwrap();
    let mut whole = Tree::new(reporting_fields_above_rows("z", &note));
    whole.compute(600.0, 300.0).unwrap();
    assert_eq!(boxes(&tree), boxes(&whole));
}
