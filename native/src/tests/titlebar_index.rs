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
    assert_eq!(tree.top_bar_background(), Some("#123456"));
    assert!(tree.hit_caches_are_fresh());

    tree.patch(vec![bar("#abcdef")]).unwrap();
    assert_eq!(tree.top_bar_background(), Some("#abcdef"));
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
    assert_eq!(tree.top_bar_background(), Some("#fedcba"));
    assert!(tree.hit_caches_are_fresh());
}
