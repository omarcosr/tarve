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
    assert_eq!(root.style.to_json()["background"], json!("#fff"));
    assert_eq!(root.children[0].style.to_json()["fontSize"], json!(14));
    // Equal styles are one (interned) whether written by index or inline.
    assert!(crate::protocol::NodeStyle::ptr_eq(
        &root.children[0].style,
        &root.children[1].style
    ));
    assert_eq!(
        root.children[0].extra().runs.as_ref().unwrap()[0]
            .style
            .get(crate::protocol::StyleKey::FontWeight),
        Some(&crate::protocol::StyleValue::Number(700.0))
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

/// `list` with a size report at the root, a reporting button in a row and a variable virtual
/// list whose rows hold texts: a tree whose every layout used to be a whole one.
fn reporting_list(label: &dyn Fn(usize) -> String, first_row: f64) -> Node {
    let mut doc = list(label);
    let mut status = node("status", "text", json!({"fontSize":14}), vec![]);
    status.text = "Status".into();
    status.report_size = true;
    doc.children.insert(0, status);
    let main = &mut doc.children[1];
    main.children[0].children[0].children[3].children[1].report_size = true;
    let keys = ["a", "b", "c", "d", "e"];
    let rows = keys
        .iter()
        .map(|key| {
            let height = if *key == "a" { first_row } else { 40.0 };
            let mut text = node(&format!("vt-{key}"), "text", json!({"fontSize":14}), vec![]);
            text.text = format!("Item {key}");
            node(
                &format!("v-{key}"),
                "row",
                json!({"height":height,"shrink":0}),
                vec![text],
            )
        })
        .collect();
    let mut virtual_list = node(
        "virtual",
        "scroll",
        json!({"height":100,"shrink":0}),
        vec![node("virtual-content", "column", json!({}), rows)],
    );
    virtual_list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":60})).unwrap());
    virtual_list.extra_mut().virtual_list = Some(
        serde_json::from_value(json!({
            "estimatedItemHeight":40,
            "itemCount":5,
            "windowStart":0,
            "windowEnd":5,
            "renderedKeys":keys.map(|key| format!("s:{key}"))
        }))
        .unwrap(),
    );
    doc.children.push(virtual_list);
    doc
}

/// Lays out `tree` as it goes and `whole` as a whole, paints `tree` on its last frame and
/// `whole` afresh: boxes and their bounds, scroll offsets and extents, layout events and the
/// frames must be the same. Whether `tree` laid out as a whole too (it paints everything then).
fn assert_as_whole(
    tree: &mut Tree,
    whole: &mut Tree,
    scene: &mut vello::Scene,
    what: &str,
) -> bool {
    let mut seen = false;
    whole.dirty.full = true;
    whole.dirty.layout = true;
    tree.compute(400.0, 300.0).unwrap();
    whole.compute(400.0, 300.0).unwrap();
    let laid_out_whole = tree.dirty.full_paint;
    assert_eq!(placed(tree), placed(whole), "{what}");
    let scrolls = |tree: &Tree| {
        let mut scrolls: Vec<String> = tree
            .entries
            .iter()
            .map(|(id, entry)| {
                format!(
                    "{id} {} {} {} {}",
                    entry.scroll, entry.scroll_max, entry.scroll_x, entry.scroll_max_x
                )
            })
            .collect();
        scrolls.sort();
        scrolls
    };
    assert_eq!(scrolls(tree), scrolls(whole), "{what}");
    assert_eq!(
        tree.take_layout_events(),
        whole.take_layout_events(),
        "{what}"
    );
    crate::glass::paint_scene(tree, 1.0, (400, 300), &mut seen, scene);
    whole.scene_cache = Default::default();
    let mut fresh = vello::Scene::new();
    crate::glass::paint_scene(whole, 1.0, (400, 300), &mut seen, &mut fresh);
    assert_eq!(
        super::retained_scene::encoded(scene),
        super::retained_scene::encoded(&fresh),
        "{what}"
    );
    laid_out_whole
}

fn texts_of(pairs: &[(&str, &str)]) -> Vec<Node> {
    pairs
        .iter()
        .map(|(id, label)| {
            let mut t = node(id, "text", json!({"fontSize":14}), vec![]);
            t.text = label.to_string();
            t
        })
        .collect()
}

#[test]
fn a_tree_reporting_sizes_lays_out_changes_within_boundaries_as_a_whole_layout_would() {
    let first = |i: usize| format!("Record {i}");
    let mut tree = Tree::new(reporting_list(&first, 40.0));
    let mut whole = Tree::new(reporting_list(&first, 40.0));
    let mut scene = vello::Scene::new();
    assert_as_whole(&mut tree, &mut whole, &mut scene, "first layout");
    // Row texts and a reporting button resized inside its row: each row lays out alone.
    let changes = || {
        let mut nodes = texts(&|i| format!("Record {i}: changed"));
        let mut button = node("b3", "button", json!({"height":28,"shrink":0}), vec![]);
        button.text = "Open everything".into();
        button.report_size = true;
        nodes.push(button);
        nodes
    };
    tree.patch(changes()).unwrap();
    whole.patch(changes()).unwrap();
    let rows_whole = assert_as_whole(&mut tree, &mut whole, &mut scene, "rows");
    assert!(!rows_whole, "laid out within the rows");
    // A virtual row's text: within the row.
    for tree in [&mut tree, &mut whole] {
        tree.patch(texts_of(&[("vt-c", "Item c, longer")])).unwrap();
    }
    let row_whole = assert_as_whole(&mut tree, &mut whole, &mut scene, "virtual row text");
    assert!(!row_whole, "laid out within the virtual row");
    // A row above the anchor grows: the list lays out alone, keeps its anchor and measures
    // the row.
    for tree in [&mut tree, &mut whole] {
        tree.patch(vec![node(
            "v-a",
            "row",
            json!({"height":60,"shrink":0}),
            vec![],
        )])
        .unwrap();
    }
    assert_as_whole(&mut tree, &mut whole, &mut scene, "virtual row height");
    assert_eq!(tree.entries["virtual"].scroll, 80.0, "the anchor kept");
    // A node starting to report its size, nothing else changed: reported at once.
    let reporting = |report: bool, label: &str| {
        let mut text = node("t5", "text", json!({"flex":1,"fontSize":14}), vec![]);
        text.text = label.into();
        text.report_size = report;
        vec![text]
    };
    for tree in [&mut tree, &mut whole] {
        tree.patch(reporting(true, "Record 5: changed")).unwrap();
    }
    assert_as_whole(&mut tree, &mut whole, &mut scene, "new report");
    // A report gone with a change: forgotten, so it is sent again when it comes back.
    for tree in [&mut tree, &mut whole] {
        tree.patch(reporting(false, "Record 5: again")).unwrap();
    }
    assert_as_whole(&mut tree, &mut whole, &mut scene, "report gone");
    for tree in [&mut tree, &mut whole] {
        tree.patch(reporting(true, "Record 5: again")).unwrap();
    }
    assert_as_whole(&mut tree, &mut whole, &mut scene, "report back");
}

/// Every box with its bounds, exactly.
fn placed(tree: &Tree) -> Vec<String> {
    let mut boxes: Vec<String> = tree
        .entries
        .iter()
        .map(|(id, entry)| format!("{id} {:?} {:?}", entry.rect, entry.bounds))
        .collect();
    boxes.sort();
    boxes
}

#[test]
fn rows_laid_out_side_by_side_are_placed_together_as_each_alone_would_be() {
    let first = |i: usize| format!("Record {i}");
    let second = |i: usize| {
        if i.is_multiple_of(7) {
            "a much longer label that no longer fits on the single line of its row".repeat(2)
        } else {
            format!("Record {i}: changed")
        }
    };
    let mut trees = [false, true].map(|alone| {
        let mut tree = Tree::new(list(&first));
        tree.placement_batches_off = alone;
        tree.compute(400.0, 300.0).unwrap();
        tree.scene(1.0);
        tree
    });
    // Within the rows, every row at once.
    for tree in &mut trees {
        tree.patch(texts(&second)).unwrap();
        tree.compute(400.0, 300.0).unwrap();
    }
    assert_eq!(placed(&trees[0]), placed(&trees[1]), "within the rows");
    // The rows below the window after the frame, all at once.
    for tree in &mut trees {
        tree.patch(texts(&first)).unwrap();
        tree.defer_offscreen = true;
        tree.compute(400.0, 300.0).unwrap();
        tree.defer_offscreen = false;
        assert!(tree.deferred_boundaries.len() > 1);
        assert!(tree.finish_deferred_layout().unwrap());
    }
    assert_eq!(placed(&trees[0]), placed(&trees[1]), "after the frame");
}

#[test]
fn a_change_overflowing_its_boundary_in_a_tree_reporting_sizes_lays_out_as_a_whole() {
    let first = |i: usize| format!("Record {i}");
    let mut tree = Tree::new(reporting_list(&first, 40.0));
    let mut whole = Tree::new(reporting_list(&first, 40.0));
    let mut scene = vello::Scene::new();
    assert_as_whole(&mut tree, &mut whole, &mut scene, "first layout");
    // The last row's text wraps far past its row: what the list scrolls grows.
    let long = "a much longer label that wraps far past the bottom of its row ".repeat(8);
    for tree in [&mut tree, &mut whole] {
        let mut text = node("t59", "text", json!({"flex":1,"fontSize":14}), vec![]);
        text.text = long.clone();
        tree.patch(vec![text]).unwrap();
    }
    assert_as_whole(&mut tree, &mut whole, &mut scene, "overflowing row");
}

/// The text of row `i` of `list`.
fn row_text(i: usize, label: &str) -> Node {
    let mut text = node(
        &format!("t{i}"),
        "text",
        json!({"flex":1,"fontSize":14}),
        vec![],
    );
    text.text = label.into();
    text
}

/// A box below the window, its blur (`filter.blur`) reaching into it from 100 on.
fn blurred(blur: f64) -> Node {
    node(
        "x",
        "view",
        json!({"width":50,"height":20,"background":"#336699","filter":{"blur":blur}}),
        vec![],
    )
}

/// `reporting_list` with a column below the window holding `blurred`.
fn reporting_above_blur(blur: f64) -> Node {
    let mut doc = reporting_list(&|i| format!("Record {i}"), 40.0);
    doc.children.push(node(
        "below",
        "column",
        json!({"position":"absolute","top":458,"left":0,"width":100,"height":40}),
        vec![blurred(blur)],
    ));
    doc
}

#[test]
fn a_blur_changed_outside_the_boundaries_of_a_tree_reporting_sizes_shows_as_a_whole_layout() {
    let mut tree = Tree::new(reporting_above_blur(0.0));
    let mut whole = Tree::new(reporting_above_blur(0.0));
    let mut scene = vello::Scene::new();
    assert_as_whole(&mut tree, &mut whole, &mut scene, "first layout");
    // With a row's text: the blur reaches into the window, and `below` paints.
    for tree in [&mut tree, &mut whole] {
        tree.patch(vec![row_text(3, "Record 3: changed"), blurred(100.0)])
            .unwrap();
    }
    assert_as_whole(&mut tree, &mut whole, &mut scene, "blur with a row's text");
    // Alone it lays nothing out; the next row's text places it as a whole layout does.
    for tree in [&mut tree, &mut whole] {
        tree.patch(vec![blurred(50.0)]).unwrap();
        tree.compute(400.0, 300.0).unwrap();
    }
    for tree in [&mut tree, &mut whole] {
        tree.patch(vec![row_text(4, "Record 4: changed")]).unwrap();
    }
    assert_as_whole(
        &mut tree,
        &mut whole,
        &mut scene,
        "blur before a row's text",
    );
    for tree in [&mut tree, &mut whole] {
        tree.patch(vec![row_text(5, "Record 5: changed")]).unwrap();
    }
    let before = tree.whole_layouts;
    assert_as_whole(&mut tree, &mut whole, &mut scene, "a row's text");
    assert_eq!(tree.whole_layouts, before, "laid out within the row");
}

#[test]
fn a_row_painting_less_in_a_tree_reporting_sizes_leaves_its_ancestors_bounds_as_a_whole_layout() {
    // The first row's text on two lines (inside its row) paints further above the list than
    // on one.
    let two_lines =
        "Record 0, a label long enough to wrap onto a second line of its row, but not a third";
    let small = |label: &str| {
        let mut text = node("t0", "text", json!({"flex":1,"fontSize":10}), vec![]);
        text.text = label.into();
        text
    };
    let first = |i: usize| format!("Record {i}");
    let mut tree = Tree::new(reporting_list(&first, 40.0));
    let mut whole = Tree::new(reporting_list(&first, 40.0));
    let mut scene = vello::Scene::new();
    assert_as_whole(&mut tree, &mut whole, &mut scene, "first layout");
    for tree in [&mut tree, &mut whole] {
        tree.patch(vec![small(two_lines)]).unwrap();
    }
    assert_as_whole(&mut tree, &mut whole, &mut scene, "two lines");
    let top = |tree: &Tree| tree.entries["c"].bounds.y0;
    let two_lines_top = top(&tree);
    for (label, what) in [("Record 0", "one line"), (two_lines, "two lines again")] {
        for tree in [&mut tree, &mut whole] {
            tree.patch(vec![small(label)]).unwrap();
        }
        let before = tree.whole_layouts;
        assert_as_whole(&mut tree, &mut whole, &mut scene, what);
        assert_eq!(
            tree.whole_layouts, before,
            "{what}: laid out within the row"
        );
        if label == "Record 0" {
            assert!(top(&tree) > two_lines_top, "the list's bounds shrank");
        }
    }
}

#[test]
fn a_scroll_area_left_short_of_its_end_in_a_tree_reporting_sizes_snaps_as_a_whole_layout() {
    let tailing = || {
        let mut doc = reporting_list(&|i| format!("Record {i}"), 40.0);
        doc.children[1].children[0].follow_tail = true;
        doc
    };
    let mut tree = Tree::new(tailing());
    let mut whole = Tree::new(tailing());
    let mut scene = vello::Scene::new();
    assert_as_whole(&mut tree, &mut whole, &mut scene, "first layout");
    for tree in [&mut tree, &mut whole] {
        let key = tree.key_of("s");
        let entry = &mut tree.entries[key];
        assert!(entry.scroll_max > 0.0);
        entry.scroll = entry.scroll_max - 0.25;
        tree.patch(vec![row_text(3, "Record 3: changed")]).unwrap();
    }
    assert_as_whole(&mut tree, &mut whole, &mut scene, "short of its end");
    assert_eq!(tree.entries["s"].scroll, tree.entries["s"].scroll_max);
}

/// Cells of fixed height under a size report, each a scroll area following its end around a
/// text.
fn tailing_cells(label: &dyn Fn(usize) -> String) -> Node {
    let cells = (0..6)
        .map(|i| {
            let mut text = node(&format!("ct{i}"), "text", json!({"fontSize":14}), vec![]);
            text.text = label(i);
            let mut scroll = node(
                &format!("cs{i}"),
                "scroll",
                json!({"height":40,"shrink":0}),
                vec![text],
            );
            scroll.follow_tail = true;
            node(
                &format!("cell{i}"),
                "column",
                json!({"direction":"column","height":48,"shrink":0}),
                vec![scroll],
            )
        })
        .collect();
    let mut status = node("status", "text", json!({"fontSize":14}), vec![]);
    status.text = "Status".into();
    status.report_size = true;
    root(vec![
        status,
        node("cells", "column", json!({"direction":"column"}), cells),
    ])
}

#[test]
fn scroll_areas_following_their_ends_in_several_boundaries_report_in_document_order() {
    let short = |i: usize| format!("Cell {i}");
    let mut tree = Tree::new(tailing_cells(&short));
    let mut whole = Tree::new(tailing_cells(&short));
    let mut scene = vello::Scene::new();
    assert_as_whole(&mut tree, &mut whole, &mut scene, "first layout");
    // Every cell's text grows past its scroll area, which follows it: each one reports.
    let long = |i: usize| format!("Cell {i} grows past its scroll area. ").repeat(12);
    let texts = || {
        (0..6)
            .rev()
            .map(|i| {
                let mut text = node(&format!("ct{i}"), "text", json!({"fontSize":14}), vec![]);
                text.text = long(i);
                text
            })
            .collect::<Vec<_>>()
    };
    tree.patch(texts()).unwrap();
    whole.patch(texts()).unwrap();
    let before = tree.whole_layouts;
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.whole_layouts, before, "laid out within the cells");
    let reported: Vec<String> = tree
        .take_layout_events()
        .iter()
        .map(|event| format!("{event:?}"))
        .collect();
    assert_eq!(reported.len(), 6, "{reported:?}");
    whole.dirty.full = true;
    whole.dirty.layout = true;
    whole.compute(400.0, 300.0).unwrap();
    let whole_reported: Vec<String> = whole
        .take_layout_events()
        .iter()
        .map(|event| format!("{event:?}"))
        .collect();
    assert_eq!(reported, whole_reported);
}

#[test]
fn a_text_line_keeping_its_box_in_a_tree_reporting_sizes_comes_out_as_a_whole_layout() {
    let first = |i: usize| format!("Record {i}");
    let mut tree = Tree::new(reporting_list(&first, 40.0));
    let mut whole = Tree::new(reporting_list(&first, 40.0));
    let mut scene = vello::Scene::new();
    assert_as_whole(&mut tree, &mut whole, &mut scene, "first layout");
    for tree in [&mut tree, &mut whole] {
        let mut status = node("status", "text", json!({"fontSize":14}), vec![]);
        status.text = "Status: all done".into();
        status.report_size = true;
        tree.patch(vec![status]).unwrap();
    }
    let before = tree.whole_layouts;
    let laid_out_whole = assert_as_whole(&mut tree, &mut whole, &mut scene, "status line");
    assert!(!laid_out_whole);
    assert_eq!(tree.whole_layouts, before, "kept its box");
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

fn reporting_list_with_textarea(follow: bool) -> Node {
    let mut doc = reporting_list(&|i| format!("Record {i}"), 40.0);
    let mut area = node(
        "ta",
        "textarea",
        json!({"width":200,"height":60,"fontSize":14,"padding":0,"shrink":0}),
        vec![],
    );
    area.extra_mut().value = Some(
        (0..10)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    area.follow_tail = follow;
    doc.children.insert(1, area);
    doc
}

#[test]
fn a_textarea_composing_in_a_tree_reporting_sizes_scrolls_and_reports_as_a_whole_layout() {
    for (follow, move_cursor) in [(true, false), (false, true)] {
        let label = format!("followTail {follow}, cursor moved {move_cursor}");
        let mut tree = Tree::new(reporting_list_with_textarea(follow));
        let mut whole = Tree::new(reporting_list_with_textarea(follow));
        let mut scene = vello::Scene::new();
        assert_as_whole(&mut tree, &mut whole, &mut scene, &label);
        let preedit = "x".repeat(60);
        for t in [&mut tree, &mut whole] {
            let _ = t.focus("ta");
            t.compute(400.0, 300.0).unwrap();
            t.ime_preedit("ta", &preedit, None);
            t.compute(400.0, 300.0).unwrap();
            if move_cursor {
                t.ime_preedit("ta", &preedit, Some((0, 0)));
                t.compute(400.0, 300.0).unwrap();
            }
            t.take_layout_events();
        }
        for t in [&mut tree, &mut whole] {
            t.patch(vec![row_text(3, "Record 3: changed")]).unwrap();
        }
        whole.dirty.full = true;
        whole.dirty.layout = true;
        tree.compute(400.0, 300.0).unwrap();
        whole.compute(400.0, 300.0).unwrap();
        assert_eq!(
            format!("{:?}", tree.take_layout_events()),
            format!("{:?}", whole.take_layout_events()),
            "{label}"
        );
        let (a, b) = (&tree.entries["ta"], &whole.entries["ta"]);
        assert_eq!(
            (a.scroll, a.scroll_max),
            (b.scroll, b.scroll_max),
            "{label}"
        );
    }
}
