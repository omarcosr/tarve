//! A layout that leaves offscreen text changes for after the frame (`defer_offscreen`,
//! `finish_deferred_layout`) ends exactly where a whole layout does.
use super::*;

fn list(label: &dyn Fn(usize) -> String) -> Node {
    let rows = (0..60)
        .map(|i| {
            let mut text = node(
                &format!("t{i}"),
                "text",
                json!({"flex":1,"fontSize":14}),
                vec![],
            );
            text.text = label(i);
            let mut button = node(
                &format!("b{i}"),
                "button",
                json!({"height":28,"shrink":0}),
                vec![],
            );
            button.text = "Open".into();
            node(
                &format!("r{i}"),
                "row",
                json!({"direction":"row","align":"center","gap":12,"height":36,"shrink":0}),
                vec![text, button],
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

fn texts(label: &dyn Fn(usize) -> String) -> Vec<Node> {
    (0..60)
        .map(|i| {
            let mut text = node(
                &format!("t{i}"),
                "text",
                json!({"flex":1,"fontSize":14}),
                vec![],
            );
            text.text = label(i);
            text
        })
        .collect()
}

fn rects(tree: &Tree) -> Vec<(String, [i64; 4])> {
    let mut out: Vec<_> = tree
        .entries
        .iter()
        .map(|(id, entry)| {
            let r = entry.rect;
            (
                id.clone(),
                [r.x0, r.y0, r.x1, r.y1].map(|v| (v * 100.0).round() as i64),
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn offscreen_texts_lay_out_after_the_frame_as_a_whole_layout_would() {
    let first = |i: usize| format!("Record {i}");
    let mut whole = Tree::new(list(&first));
    let mut deferred = Tree::new(list(&first));
    for tree in [&mut whole, &mut deferred] {
        tree.compute(400.0, 300.0).unwrap();
        tree.scene(1.0);
    }
    // Every label changes, some wrapping onto a second line inside their row.
    let second = |i: usize| {
        if i.is_multiple_of(7) {
            "a much longer label that no longer fits on the single line of its row".repeat(2)
        } else {
            format!("Record {i}: changed")
        }
    };
    whole.patch(texts(&second)).unwrap();
    deferred.patch(texts(&second)).unwrap();
    whole.compute(400.0, 300.0).unwrap();
    deferred.defer_offscreen = true;
    deferred.compute(400.0, 300.0).unwrap();
    deferred.defer_offscreen = false;
    // Rows below the window wait; the visible ones are laid out already.
    assert!(!deferred.deferred_boundaries.is_empty());
    assert!(
        !deferred
            .deferred_boundaries
            .contains(&deferred.key_of("r0"))
    );
    assert!(
        deferred
            .deferred_boundaries
            .contains(&deferred.key_of("r50"))
    );
    let visible = |tree: &Tree| tree.entries["t1"].rect;
    assert_eq!(visible(&whole), visible(&deferred));
    assert!(deferred.finish_deferred_layout().unwrap());
    assert!(!deferred.finish_deferred_layout().unwrap());
    assert_eq!(rects(&whole), rects(&deferred));
    for i in [0, 7, 49, 56] {
        let id = format!("t{i}");
        assert_eq!(
            whole.text.measure(whole.key_of(&id), None),
            deferred.text.measure(deferred.key_of(&id), None),
            "{id}"
        );
    }
    // A scroll after it shows the new texts.
    deferred.scene(1.0);
}

#[test]
fn a_deferred_row_removed_before_the_next_frame_is_not_laid_out() {
    let first = |i: usize| format!("Record {i}");
    let second = |i: usize| format!("Record {i}: changed");
    let mut whole = Tree::new(list(&first));
    let mut deferred = Tree::new(list(&first));
    for tree in [&mut whole, &mut deferred] {
        tree.compute(400.0, 300.0).unwrap();
        tree.scene(1.0);
        tree.patch(texts(&second)).unwrap();
    }
    whole.compute(400.0, 300.0).unwrap();
    deferred.defer_offscreen = true;
    deferred.compute(400.0, 300.0).unwrap();
    deferred.defer_offscreen = false;
    assert!(
        deferred
            .deferred_boundaries
            .contains(&deferred.key_of("r50"))
    );
    // No frame finished it (a failed present): the row goes before the next one.
    let removal = || {
        let mut mutations = vec![TreeMutation::Children {
            id: "c".into(),
            children: (0..60)
                .filter(|&i| i != 50)
                .map(|i| format!("r{i}"))
                .collect(),
        }];
        mutations.extend(["r50", "t50", "b50"].map(|id| TreeMutation::Remove { id: id.into() }));
        mutations
    };
    whole.mutate(removal()).unwrap();
    deferred.mutate(removal()).unwrap();
    assert!(deferred.finish_deferred_layout().unwrap());
    whole.compute(400.0, 300.0).unwrap();
    deferred.compute(400.0, 300.0).unwrap();
    assert_eq!(rects(&whole), rects(&deferred));
}

#[test]
fn a_compute_lays_out_what_was_deferred_before_anything_new() {
    let first = |i: usize| format!("Record {i}");
    let mut tree = Tree::new(list(&first));
    tree.compute(400.0, 300.0).unwrap();
    tree.patch(texts(&|i| format!("Second {i}"))).unwrap();
    tree.defer_offscreen = true;
    tree.compute(400.0, 300.0).unwrap();
    tree.defer_offscreen = false;
    assert!(!tree.deferred_boundaries.is_empty());
    tree.patch(texts(&|i| format!("Third {i}"))).unwrap();
    tree.compute(400.0, 300.0).unwrap();
    assert!(tree.deferred_boundaries.is_empty() && tree.deferred_texts.is_empty());
    let mut fresh = Tree::new(list(&|i| format!("Third {i}")));
    fresh.compute(400.0, 300.0).unwrap();
    assert_eq!(rects(&tree), rects(&fresh));
}

#[test]
fn texts_far_offscreen_drop_their_layouts_and_paint_the_same_when_back() {
    let label = |i: usize| format!("Record {i}");
    let mut tree = Tree::new(list(&label));
    tree.compute(400.0, 300.0).unwrap();
    tree.scene(1.0);
    let rects_before = rects(&tree);
    assert!(tree.evict_offscreen_texts());
    // Rows on screen (and a window's height around) keep theirs; the far ones are dropped.
    assert!(tree.text.layouts.contains_key(&tree.key_of("t0")));
    assert!(!tree.text.layouts.contains_key(&tree.key_of("t55")));
    assert!(tree.text.evicted.contains_key(&tree.key_of("t55")));
    // Nothing new shaped: a second call does nothing.
    assert!(!tree.evict_offscreen_texts());
    // A whole layout answers from the kept sizes and leaves every box where it was.
    tree.dirty.full = true;
    tree.dirty.layout = true;
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(rects(&tree), rects_before);
    assert!(
        !tree.text.layouts.contains_key(&tree.key_of("t55")),
        "sizes came from the cache"
    );
    // Scrolled to the end, the dropped rows shape again and paint like a tree that never dropped them.
    let mut fresh = Tree::new(list(&label));
    fresh.compute(400.0, 300.0).unwrap();
    for tree in [&mut tree, &mut fresh] {
        tree.scroll_to_2d("s", 0.0, 10_000.0);
        tree.compute(400.0, 300.0).unwrap();
        tree.scene(1.0);
    }
    assert!(tree.text.layouts.contains_key(&tree.key_of("t55")));
    assert_eq!(rects(&tree), rects(&fresh));
    // A new text in a dropped row measures right.
    tree.patch(texts(&|i| {
        if i == 2 {
            "a much longer label that wraps inside its row ".repeat(3)
        } else {
            label(i)
        }
    }))
    .unwrap();
    fresh
        .patch(texts(&|i| {
            if i == 2 {
                "a much longer label that wraps inside its row ".repeat(3)
            } else {
                label(i)
            }
        }))
        .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    fresh.compute(400.0, 300.0).unwrap();
    assert_eq!(rects(&tree), rects(&fresh));
}

#[test]
fn a_document_style_table_gives_nodes_their_styles() {
    let json = r##"{"styles":[{"background":"#fff"},{"flex":1,"fontSize":14}],"version":64,
        "window":{"title":"w","width":100.0,"height":100.0,"minWidth":10.0,"minHeight":10.0,"background":"#fff"},
        "root":{"id":"root","kind":"window","style":0,"children":[
          {"id":"a","kind":"text","style":1,"children":[],"text":"a","runs":[{"start":0,"end":1,"style":{"fontWeight":700}}]},
          {"id":"b","kind":"text","style":{"flex":1,"fontSize":14},"children":[],"text":"b"}]}}"##;
    let document: crate::protocol::Document = serde_json::from_str(json).unwrap();
    crate::protocol::clear_style_table();
    let root = &document.root;
    assert_eq!(root.style["background"], json!("#fff"));
    assert_eq!(root.children[0].style["fontSize"], json!(14));
    // Equal styles are one (interned) whether written by index or inline.
    assert!(std::sync::Arc::ptr_eq(
        root.children[0].style.shared(),
        root.children[1].style.shared()
    ));
    assert_eq!(
        root.children[0].extra().runs[0]["style"]["fontWeight"],
        json!(700)
    );
    // An index past the table is an error, not a default style.
    let bad = json.replace(r#""style":1"#, r#""style":7"#);
    assert!(serde_json::from_str::<crate::protocol::Document>(&bad).is_err());
    crate::protocol::clear_style_table();
}

#[test]
fn rounding_only_what_a_layout_changed_ends_where_rounding_everything_does() {
    let label = |i: usize| format!("Record {i}");
    let mut full = Tree::new(list(&label));
    full.layout.set_reuse_rounding(false);
    let mut trees = vec![full, Tree::new(list(&label))];
    let row = |i: usize, height: f64| {
        node(
            &format!("r{i}"),
            "row",
            json!({"direction":"row","align":"center","gap":12,"height":height,"shrink":0}),
            vec![],
        )
    };
    let button = |i: usize, width: f64| {
        let mut button = node(
            &format!("b{i}"),
            "button",
            json!({"height":28.25,"shrink":0,"width":width}),
            vec![],
        );
        button.text = "Open".into();
        button
    };
    let check = |trees: &[Tree], step: &str| {
        assert_eq!(rects(&trees[0]), rects(&trees[1]), "{step}");
    };
    for tree in &mut trees {
        // A button's rounded height depends on where its row is.
        tree.patch((0..60).map(|i| button(i, 60.0)).collect())
            .unwrap();
        tree.compute(400.0, 300.0).unwrap();
        tree.scene(1.0);
    }
    // Fractional sizes move the rows below by fractions of a pixel.
    for (height, width) in [(36.375, 61.25), (35.625, 60.5), (35.625, 60.75)] {
        for tree in &mut trees {
            tree.patch(vec![row(3, height), button(10, width)]).unwrap();
            tree.compute(400.0, 300.0).unwrap();
        }
        check(&trees, &format!("height {height}, width {width}"));
    }
    for tree in &mut trees {
        tree.mutate(vec![
            TreeMutation::Children {
                id: "r5".into(),
                children: vec!["t5".into()],
            },
            TreeMutation::Children {
                id: "r6".into(),
                children: vec!["t6".into(), "b5".into(), "b6".into()],
            },
        ])
        .unwrap();
        tree.compute(400.0, 300.0).unwrap();
    }
    check(&trees, "reparented");
    for tree in &mut trees {
        tree.patch(vec![button(5, 40.5), row(6, 36.75)]).unwrap();
        tree.compute(400.0, 300.0).unwrap();
    }
    check(&trees, "after reparenting");
    let changed = |i: usize| format!("Record {i}: changed");
    for tree in &mut trees {
        tree.patch(texts(&changed)).unwrap();
        tree.defer_offscreen = true;
        tree.compute(400.0, 300.0).unwrap();
        tree.defer_offscreen = false;
        assert!(!tree.deferred_boundaries.is_empty());
    }
    check(&trees, "deferred");
    for tree in &mut trees {
        assert!(tree.finish_deferred_layout().unwrap());
    }
    check(&trees, "deferred subtrees laid out");
    for tree in &mut trees {
        tree.patch(vec![row(40, 36.875), row(2, 36.125)]).unwrap();
        tree.compute(400.0, 300.0).unwrap();
    }
    check(&trees, "after the deferred subtrees");

    let mut full = Tree::new(fractional_rows());
    full.layout.set_reuse_rounding(false);
    let mut trees = vec![full, Tree::new(fractional_rows())];
    let bar = |height: f64| node("bar", "view", json!({"height":height,"shrink":0}), vec![]);
    for tree in &mut trees {
        tree.compute(400.0, 300.0).unwrap();
    }
    for (step, height) in [("bar grown", 20.375), ("bar unchanged", 20.375)] {
        for tree in &mut trees {
            tree.patch(vec![bar(height)]).unwrap();
            tree.dirty.layout = true;
            tree.compute(400.0, 300.0).unwrap();
        }
        check(&trees, step);
    }
    // The dot keeps its place in its parent, whose own offset differs by a fraction.
    for tree in &mut trees {
        tree.mutate(vec![
            TreeMutation::Children {
                id: "a".into(),
                children: vec![],
            },
            TreeMutation::Children {
                id: "b".into(),
                children: vec!["dot".into()],
            },
        ])
        .unwrap();
        tree.compute(400.0, 300.0).unwrap();
    }
    check(&trees, "dot moved into b");
    for tree in &mut trees {
        tree.mutate(vec![TreeMutation::Children {
            id: "root".into(),
            children: ["bar", "b", "a", "list"].map(String::from).to_vec(),
        }])
        .unwrap();
        tree.compute(400.0, 300.0).unwrap();
    }
    check(&trees, "holders swapped");
    // Far rows wait while the bar moves them by a fraction.
    for tree in &mut trees {
        tree.patch(vec![bar(20.0)]).unwrap();
        tree.dirty.full = true;
        tree.defer_offscreen = true;
        tree.compute(400.0, 300.0).unwrap();
        assert!(tree.deferred_subtrees.contains(&tree.key_of("row-30")));
    }
    check(&trees, "rows deferred");
    // Past the bound of a resize's deferrals the next whole layout lays every row out, as it
    // was: nothing inside the rows changed.
    for tree in &mut trees {
        tree.deferring_since =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1));
        tree.dirty.layout = true;
        tree.dirty.full = true;
        tree.compute(400.0, 301.0).unwrap();
        tree.defer_offscreen = false;
        assert!(tree.deferred_subtrees.is_empty());
    }
    check(&trees, "rows undeferred");
    for tree in &mut trees {
        tree.patch(vec![bar(20.625)]).unwrap();
        tree.compute(400.0, 301.0).unwrap();
    }
    check(&trees, "after the undeferred rows");
}

/// Boxes whose rounded heights depend on where they are: a bar, two holders at different
/// fractional offsets (`a` holds a dot) and rows a whole layout may leave out (a column that
/// clips).
fn fractional_rows() -> Node {
    let rows = (0..60)
        .map(|i| {
            node(
                &format!("row-{i}"),
                "row",
                json!({"width":"100%","height":40,"shrink":0}),
                vec![
                    node(
                        &format!("left-{i}"),
                        "view",
                        json!({"width":30,"height":10.25}),
                        vec![],
                    ),
                    node(
                        &format!("fill-{i}"),
                        "view",
                        json!({"flex":1,"height":10.25}),
                        vec![],
                    ),
                ],
            )
        })
        .collect();
    let dot = node("dot", "view", json!({"width":10,"height":10.25}), vec![]);
    root(vec![
        node("bar", "view", json!({"height":20,"shrink":0}), vec![]),
        node("a", "view", json!({"height":30.375,"shrink":0}), vec![dot]),
        node("b", "view", json!({"height":30.625,"shrink":0}), vec![]),
        node(
            "list",
            "scroll",
            json!({"flex":1,"minHeight":0}),
            vec![node(
                "rows",
                "column",
                json!({"direction":"column","overflow":"hidden","shrink":0}),
                rows,
            )],
        ),
    ])
}
