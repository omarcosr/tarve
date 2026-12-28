use super::*;

fn bar(background: &str) -> Node {
    node(
        "bar",
        "titlebar",
        json!({"height":40,"background":background}),
        vec![],
    )
}

fn content() -> Node {
    node("content", "view", json!({"flex":1}), vec![])
}

fn tree_without_bar() -> Tree {
    let mut tree = Tree::new(root(vec![content()]));
    tree.viewport = (0.0, 24.0, 1024.0, 760.0);
    tree.compute(1024.0, 760.0).unwrap();
    tree
}

#[test]
fn titlebar_background_index_tracks_create_patch_remove_and_update() {
    let mut tree = tree_without_bar();
    assert_eq!(tree.top_bar_background(), None);

    tree.mutate(vec![
        TreeMutation::Create {
            node: Box::new(bar("#123456")),
        },
        TreeMutation::Children {
            id: "root".into(),
            children: vec!["bar".into(), "content".into()],
        },
    ])
    .unwrap();
    tree.compute(1024.0, 760.0).unwrap();
    assert_eq!(tree.top_bar_background().as_deref(), Some("#123456"));
    assert!(tree.hit_caches_are_fresh());

    tree.patch(vec![bar("#abcdef")]).unwrap();
    assert_eq!(tree.top_bar_background().as_deref(), Some("#abcdef"));
    assert!(tree.hit_caches_are_fresh());

    tree.mutate(vec![
        TreeMutation::Children {
            id: "root".into(),
            children: vec!["content".into()],
        },
        TreeMutation::Remove { id: "bar".into() },
    ])
    .unwrap();
    assert_eq!(tree.top_bar_background(), None);
    assert!(tree.hit_caches_are_fresh());

    tree.update(root(vec![bar("#fedcba"), content()]));
    tree.compute(1024.0, 760.0).unwrap();
    assert_eq!(tree.top_bar_background().as_deref(), Some("#fedcba"));
    assert!(tree.hit_caches_are_fresh());
}

fn maximize_button(action: &str) -> Node {
    serde_json::from_value(json!({"id":"max","kind":"pressable","windowAction":action,
        "style":{"width":46,"height":32},"children":[]}))
    .unwrap()
}

/// A patch keeps the children a node has.
fn bar_at(left: f64, children: Vec<Node>) -> Node {
    node(
        "bar",
        "titlebar",
        json!({"height":40,"padding":{"left":left}}),
        children,
    )
}

#[test]
fn the_titlebar_maximize_button_is_where_the_last_layout_put_it() {
    let left = |tree: &Tree| tree.maximize_button_rect().map(|rect| rect.x0.round());
    let mut tree = Tree::new(root(vec![
        bar_at(100.0, vec![maximize_button("toggleMaximize")]),
        content(),
    ]));
    tree.compute(1024.0, 760.0).unwrap();
    assert_eq!(left(&tree), Some(100.0));

    tree.patch(vec![bar_at(300.0, vec![])]).unwrap();
    tree.compute(1024.0, 760.0).unwrap();
    assert_eq!(left(&tree), Some(300.0), "a patch moved it");

    tree.patch(vec![maximize_button("minimize")]).unwrap();
    tree.compute(1024.0, 760.0).unwrap();
    assert_eq!(left(&tree), None, "another action is no maximize button");
    assert!(tree.hit_caches_are_fresh());

    tree.update(root(vec![maximize_button("toggleMaximize"), content()]));
    tree.compute(1024.0, 760.0).unwrap();
    assert_eq!(
        left(&tree),
        None,
        "outside a TitleBar it is not the caption's"
    );
    assert!(tree.hit_caches_are_fresh());
}
