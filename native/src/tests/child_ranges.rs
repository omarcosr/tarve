//! Long lists in layout order paint and hit-test only the children near the window
//! (`Tree::children_in_y`), with the same outcome as walking every child.
use super::*;

/// `count` rows of 40 px in a clipping column of a scroll area; `row` builds each.
fn list(count: usize, row: impl Fn(usize) -> Node) -> Node {
    root(vec![node(
        "list",
        "scroll",
        json!({"flex":1,"minHeight":0}),
        vec![node(
            "rows",
            "column",
            json!({"overflow":"hidden","shrink":0}),
            (0..count).map(row).collect(),
        )],
    )])
}

fn plain_row(index: usize) -> Node {
    node(
        &format!("row-{index}"),
        "row",
        json!({"width":"100%","height":40,"shrink":0}),
        vec![],
    )
}

fn frame(tree: &mut Tree) {
    tree.defer_offscreen = true;
    tree.compute(600.0, 300.0).unwrap();
    tree.defer_offscreen = false;
}

fn painted(tree: &mut Tree) -> PaintRecorder {
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    recorder
}

#[test]
fn a_row_whose_content_overflows_past_later_rows_once_laid_out_late_still_paints_and_hits() {
    let red = crate::tree::color("#ff0000");
    let rows = |count: usize| {
        list(count, |index| {
            let mut row = plain_row(index);
            if index == 160 {
                row.children = vec![node(
                    "tall",
                    "pressable",
                    json!({"width":50,"height":300,"shrink":0,"background":"#ff0000"}),
                    vec![],
                )];
            }
            row
        })
    };
    // Rows created under a laid-out list wait offscreen until a scroll brings them near.
    let mut tree = Tree::new(rows(0));
    frame(&mut tree);
    tree.update(rows(200));
    frame(&mut tree);
    assert!(tree.deferred_subtrees.contains(&tree.key_of("row-160")));
    painted(&mut tree);
    // Row 160 lies above the window; what it holds reaches 130 px into it, past rows 161-163.
    let scroll = 164.0 * 40.0 + 10.0;
    tree.scroll_to_2d("list", 0.0, scroll);
    tree.compute(600.0, 300.0).unwrap();
    assert!(
        painted(&mut tree)
            .fills
            .iter()
            .any(|(color, _)| *color == red),
        "the overflow showing in the window paints"
    );
    let tall = tree.entries["tall"].rect;
    tree.pointer_move(tall.center().x, tall.y1 - 20.0 - scroll);
    assert_eq!(tree.hovered.as_deref(), Some("tall"));
}

#[test]
fn a_drop_shadow_given_to_a_row_just_above_the_window_paints_into_it() {
    let row = |index: usize, shadow: bool| {
        let mut style = json!({"width":"100%","height":40,"shrink":0,"background":"#202020"});
        if shadow {
            style["filter"] = json!({"dropShadow":{"x":0,"y":30,"blur":4,"color":"#ff0000"}});
        }
        node(&format!("row-{index}"), "view", style, vec![])
    };
    let mut tree = Tree::new(list(200, |index| row(index, false)));
    tree.compute(600.0, 300.0).unwrap();
    painted(&mut tree);
    // Row 9 ends 10 px above the window; its shadow falls 30 px below it.
    tree.scroll_to_2d("list", 0.0, 10.0 * 40.0 + 10.0);
    tree.patch(vec![row(9, true)]).unwrap();
    tree.compute(600.0, 300.0).unwrap();
    assert!(
        painted(&mut tree)
            .images
            .iter()
            .any(|(key, ..)| key == "filter:row-9"),
        "the shadowed row paints"
    );
}

/// 300 rows of varied heights, each holding a pressable with a hover style; with `overflow`,
/// every fourth row's pressable reaches past the rows below it (their bounds out of order).
fn varied_rows(side: &str, overflow: bool) -> Vec<Node> {
    (0..300)
        .map(|index| {
            let height = 20 + (index % 5) * 6;
            let tall = if overflow && index % 4 == 0 { 3 } else { 1 };
            let colour = ["#ff0000", "#00ff00", "#0000ff"][index % 3];
            node(
                &format!("{side}-row-{index}"),
                "row",
                json!({"width":"100%","height":height,"shrink":0,"background":colour}),
                vec![node(
                    &format!("{side}-press-{index}"),
                    "pressable",
                    json!({
                        "width":40 + (index % 4) * 30,
                        "height":height * tall - 4,
                        "shrink":0,
                        "hover":{"background":"#888888"}
                    }),
                    vec![],
                )],
            )
        })
        .collect()
}

/// A scroll area holding `rows` directly (as `<Scroll>{rows}</Scroll>` does) or in a column.
fn scroll(id: &str, rows: Vec<Node>, column: bool) -> Node {
    let content = if column {
        vec![node(
            &format!("{id}-rows"),
            "column",
            json!({"shrink":0}),
            rows,
        )]
    } else {
        rows
    };
    node(id, "scroll", json!({"flex":1,"minHeight":0}), content)
}

fn trees(children: impl Fn() -> Vec<Node>) -> (Tree, Tree) {
    let tree = || {
        let mut tree = Tree::new(root(children()));
        tree.compute(600.0, 300.0).unwrap();
        tree
    };
    let mut walked = tree();
    walked.child_ranges_off = true;
    (tree(), walked)
}

fn scroll_both(ranged: &mut Tree, walked: &mut Tree, offsets: &[(&str, f64)]) {
    for tree in [ranged, walked] {
        for &(id, y) in offsets {
            tree.scroll_to_2d(id, 0.0, y);
        }
        tree.compute(600.0, 300.0).unwrap();
    }
}

/// What paints, what the pointer finds and the hover chain under it, across the window.
fn assert_same(ranged: &mut Tree, walked: &mut Tree) {
    assert_eq!(painted(ranged).fills, painted(walked).fills);
    for x in (5..600).step_by(25) {
        for y in (1..300).step_by(7) {
            let (x, y) = (f64::from(x), f64::from(y));
            ranged.pointer_move(x, y);
            walked.pointer_move(x, y);
            assert_eq!(ranged.hovered, walked.hovered, "at {x}, {y}");
            assert_eq!(ranged.hover_path(), walked.hover_path(), "at {x}, {y}");
        }
    }
    // Painted with the last pointer's hover style.
    assert_eq!(painted(ranged).fills, painted(walked).fills);
}

#[test]
fn long_lists_in_a_column_directly_in_a_scroll_or_out_of_order_paint_and_hit_as_every_row_does() {
    let (mut ranged, mut walked) = trees(|| {
        vec![node(
            "lists",
            "row",
            json!({"direction":"row","flex":1,"minHeight":0}),
            vec![
                scroll("column", varied_rows("column", false), true),
                scroll("direct", varied_rows("direct", false), false),
                scroll("unordered", varied_rows("unordered", true), true),
            ],
        )]
    });
    for offsets in [
        [0.0, 0.0, 0.0],
        [1234.0, 77.0, 1500.0],
        [5000.0, 2950.0, 4321.0],
        [7.0, 99_999.0, 99_999.0],
    ] {
        let offsets: Vec<(&str, f64)> = ["column", "direct", "unordered"]
            .into_iter()
            .zip(offsets)
            .collect();
        scroll_both(&mut ranged, &mut walked, &offsets);
        assert_same(&mut ranged, &mut walked);
    }
}

#[test]
fn a_long_list_with_sticky_rows_stays_culled_and_paints_and_hits_as_every_row_does() {
    let rows = || {
        let rows = (0..300)
            .map(|index| {
                let background = ["#202020", "#404040"][index % 2];
                let mut style = json!({"width":"100%","height":40,"shrink":0,
                    "background":background});
                if index % 50 == 0 {
                    style["position"] = json!("sticky");
                    style["top"] = json!(0);
                    style["background"] = json!("#ff0000");
                } else if index == 299 {
                    style["position"] = json!("sticky");
                    style["bottom"] = json!(0);
                    style["background"] = json!("#0000ff");
                }
                node(&format!("row-{index}"), "pressable", style, vec![])
            })
            .collect();
        vec![scroll("sticky", rows, true)]
    };
    let (mut ranged, mut walked) = trees(rows);
    for offset in [0.0, 1000.0, 2010.0, 5000.0, 11_000.0] {
        scroll_both(&mut ranged, &mut walked, &[("sticky", offset)]);
        ranged.child_ranges_used.set(0);
        assert_same(&mut ranged, &mut walked);
        assert!(
            ranged.child_ranges_used.get() > 0,
            "the list is culled at {offset}"
        );
    }
}

#[test]
fn a_transformed_control_elsewhere_leaves_a_long_list_culled() {
    let row = |list: &str, index: usize| {
        node(
            &format!("{list}-row-{index}"),
            "row",
            json!({"width":"100%","height":40,"shrink":0,"background":"#202020"}),
            vec![],
        )
    };
    // Row 5 of `focused` moves 250 px down while focused: no patch, no layout.
    let lists = || {
        let mut focused: Vec<Node> = (0..300).map(|index| row("focused", index)).collect();
        focused[5] = node(
            "focused-row-5",
            "pressable",
            json!({
                "width":"100%","height":40,"shrink":0,"background":"#ff0000",
                "focus":{"transform":{"y":250}}
            }),
            vec![],
        );
        vec![
            node(
                "toolbar",
                "row",
                json!({"direction":"row","height":40,"shrink":0}),
                vec![
                    node(
                        "button",
                        "pressable",
                        json!({"width":80,"height":30,"active":{"transform":{"scale":0.95}}}),
                        vec![],
                    ),
                    node(
                        "badge",
                        "view",
                        json!({"width":20,"height":20,"transform":{"x":5}}),
                        vec![],
                    ),
                ],
            ),
            node(
                "lists",
                "row",
                json!({"direction":"row","flex":1,"minHeight":0}),
                vec![
                    scroll(
                        "plain",
                        (0..300).map(|index| row("plain", index)).collect(),
                        false,
                    ),
                    scroll("focused", focused, false),
                ],
            ),
        ]
    };
    let (mut ranged, mut walked) = trees(lists);
    scroll_both(&mut ranged, &mut walked, &[("plain", 2000.0)]);
    ranged.child_ranges_used.set(0);
    assert_same(&mut ranged, &mut walked);
    assert!(
        ranged.child_ranges_used.get() > 0,
        "the plain list is culled"
    );
    let red = crate::tree::color("#ff0000");
    for tree in [&mut ranged, &mut walked] {
        tree.focus("focused-row-5");
        assert_eq!(tree.focused.as_deref(), Some("focused-row-5"));
    }
    // Scrolled 100 px past the window's top, the focused row paints 150 px into it.
    let past = walked.entries["focused-row-5"].rect.y1 + 100.0 - walked.entries["focused"].rect.y0;
    scroll_both(&mut ranged, &mut walked, &[("focused", past)]);
    let walked_fills = painted(&mut walked).fills;
    assert!(walked_fills.iter().any(|(color, _)| *color == red));
    assert_eq!(painted(&mut ranged).fills, walked_fills);
}
