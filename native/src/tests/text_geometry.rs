//! A text change that keeps its box (`Tree::stretched_text_line`) comes out as a whole layout
//! of the new text would.
use super::*;

fn text(id: &str, style: serde_json::Value, label: &str) -> Node {
    let mut t = node(id, "text", style, vec![]);
    t.text = label.into();
    t
}

/// Lays out `scene` with `before`, changes the label to `after` and lays out again, beside a
/// tree laid out with `after` from the start.
fn changed_and_whole(scene: impl Fn(&str) -> Node, before: &str, after: &str) -> (Tree, Tree) {
    let mut tree = Tree::new(scene(before));
    tree.compute(600.0, 300.0).unwrap();
    tree.scene(1.0);
    tree.patch(vec![text("label", json!({"fontSize":14}), after)])
        .unwrap();
    tree.compute(600.0, 300.0).unwrap();
    let mut whole = Tree::new(scene(after));
    whole.compute(600.0, 300.0).unwrap();
    (tree, whole)
}

#[test]
fn a_label_in_a_column_stretched_across_the_window_keeps_its_box_as_a_whole_layout_places_it() {
    let mut tree = Tree::new(panel("stretch", "Hi"));
    tree.compute(600.0, 300.0).unwrap();
    change_keeping_the_box(&mut tree);
    let mut whole = Tree::new(panel("stretch", LONG));
    whole.compute(600.0, 300.0).unwrap();
    for id in ["panel", "label", "fill"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
    // Then at a width no layout of either tree saw before, where the new text wraps.
    let line = tree.entries["label"].rect;
    relayout(&mut tree, 120.0);
    relayout(&mut whole, 120.0);
    assert!(whole.entries["label"].rect.height() > line.height());
    for id in ["panel", "label", "fill"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
}

fn panel(align: &str, label: &str) -> Node {
    root(vec![node(
        "panel",
        "view",
        json!({"padding":16,"align":align}),
        vec![
            text("label", json!({"fontSize":14}), label),
            node("fill", "view", json!({"flex":1}), vec![]),
        ],
    )])
}

fn relayout(tree: &mut Tree, width: f32) {
    tree.dirty.layout = true;
    tree.dirty.full = true;
    tree.compute(width, 300.0).unwrap();
}

const LONG: &str = "Revision 10 of a longer label";

/// Changes the label to `LONG`, asserting that it kept its box unmeasured.
fn change_keeping_the_box(tree: &mut Tree) {
    tree.scene(1.0);
    let measured = tree.measure_calls;
    tree.patch(vec![text("label", json!({"fontSize":14}), LONG)])
        .unwrap();
    tree.compute(600.0, 300.0).unwrap();
    assert_eq!(
        tree.measure_calls, measured,
        "the label keeps its box unmeasured"
    );
}

#[test]
fn a_label_that_kept_its_box_lays_out_anew_at_a_width_laid_out_before() {
    let mut tree = Tree::new(panel("stretch", "Hi"));
    tree.compute(600.0, 300.0).unwrap();
    relayout(&mut tree, 120.0);
    relayout(&mut tree, 600.0);
    change_keeping_the_box(&mut tree);
    relayout(&mut tree, 120.0);
    let mut whole = Tree::new(panel("stretch", LONG));
    whole.compute(600.0, 300.0).unwrap();
    relayout(&mut whole, 120.0);
    for id in ["panel", "label", "fill"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
}

#[test]
fn a_label_that_kept_its_box_lays_out_anew_when_its_column_centers_it_again() {
    let align = |align: &str| node("panel", "view", json!({"padding":16,"align":align}), vec![]);
    let mut tree = Tree::new(panel("center", "Hi"));
    tree.compute(600.0, 300.0).unwrap();
    tree.patch(vec![align("stretch")]).unwrap();
    tree.compute(600.0, 300.0).unwrap();
    change_keeping_the_box(&mut tree);
    tree.patch(vec![align("center")]).unwrap();
    tree.compute(600.0, 300.0).unwrap();
    let mut whole = Tree::new(panel("center", LONG));
    whole.compute(600.0, 300.0).unwrap();
    for id in ["panel", "label", "fill"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
}

#[test]
fn a_shrinking_label_in_a_fixed_height_row_of_an_absolute_column_narrows_the_column() {
    let scene = |label: &str| {
        root(vec![node(
            "card",
            "view",
            json!({"width":400,"height":200}),
            vec![node(
                "popup",
                "view",
                json!({"position":"absolute","left":0,"top":0}),
                vec![node(
                    "line",
                    "row",
                    json!({"height":24,"shrink":0}),
                    vec![text("label", json!({"fontSize":14}), label)],
                )],
            )],
        )])
    };
    let (tree, whole) = changed_and_whole(scene, "A considerably longer label", "Short");
    for id in ["popup", "line", "label"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
}

/// A clipping sidebar of fixed width beside a flexible pane, its rows of fixed height.
fn sidebar(label: &str) -> Node {
    let rows: Vec<Node> = (0..60)
        .map(|i| {
            node(
                &format!("r{i}"),
                "row",
                json!({"height":36,"shrink":0}),
                vec![text(
                    &format!("t{i}"),
                    json!({"flex":1,"fontSize":14}),
                    &if i == 50 {
                        label.into()
                    } else {
                        format!("Record {i}")
                    },
                )],
            )
        })
        .collect();
    root(vec![node(
        "main",
        "row",
        json!({"flex":1}),
        vec![
            node(
                "side",
                "view",
                json!({"width":200,"overflow":"hidden"}),
                rows,
            ),
            node("pane", "view", json!({"flex":1}), vec![]),
        ],
    )])
}

#[test]
fn a_row_of_a_clipping_fixed_width_sidebar_lays_out_alone() {
    let mut tree = Tree::new(sidebar("Record 50"));
    tree.compute(600.0, 300.0).unwrap();
    tree.scene(1.0);
    tree.patch(vec![text(
        "t50",
        json!({"flex":1,"fontSize":14}),
        "Changed 50",
    )])
    .unwrap();
    tree.defer_offscreen = true;
    tree.compute(600.0, 300.0).unwrap();
    tree.defer_offscreen = false;
    assert!(
        tree.deferred_boundaries.contains(&tree.key_of("r50")),
        "the far row is a layout boundary"
    );
    assert!(tree.finish_deferred_layout().unwrap());
    let mut whole = Tree::new(sidebar("Changed 50"));
    whole.compute(600.0, 300.0).unwrap();
    for id in ["side", "pane", "r50", "t50"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
}

#[test]
fn a_shrinking_label_in_an_absolute_column_narrows_the_column() {
    let scene = |label: &str| {
        root(vec![node(
            "card",
            "view",
            json!({"width":400,"height":200}),
            vec![node(
                "popup",
                "view",
                json!({"position":"absolute","left":0,"top":0}),
                vec![text("label", json!({"fontSize":14}), label)],
            )],
        )])
    };
    let (tree, whole) = changed_and_whole(scene, "A considerably longer label", "Short");
    for id in ["popup", "label"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
}

#[test]
fn a_shrinking_label_in_a_fixed_width_item_of_an_overflowing_row_narrows_the_item() {
    let scene = |label: &str| {
        root(vec![node(
            "row",
            "row",
            json!({"width":200,"height":40,"shrink":0}),
            vec![
                node(
                    "item",
                    "view",
                    json!({"width":150}),
                    vec![text("label", json!({"fontSize":14}), label)],
                ),
                node(
                    "other",
                    "view",
                    json!({"width":150,"height":10,"shrink":0}),
                    vec![],
                ),
            ],
        )])
    };
    let (tree, whole) = changed_and_whole(scene, "Supercalifragilistic", "Tiny");
    for id in ["item", "label", "other"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
}
