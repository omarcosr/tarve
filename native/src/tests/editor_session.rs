//! Android's soft keyboard edits (`editor_session`): a composition ends committed once in the field
//! it started in, and what a connection sends after its field lost focus, or after the tree
//! dropped its composition, never reaches another field or a caret that moved.
use super::*;
use crate::editor_session::{Edit, EditorSession};
use crate::protocol::SelectionDirection;

fn fields(ids: &[&str], value: &str) -> Tree {
    let children: Vec<serde_json::Value> = ids
        .iter()
        .map(|id| {
            json!({"id":id,"kind":"input","value":value,
                "style":{"width":300,"height":30,"fontSize":14},"children":[]})
        })
        .collect();
    let root: Node =
        serde_json::from_value(json!({"id":"root","kind":"window","children":children})).unwrap();
    let mut tree = Tree::new(root);
    tree.compute(400.0, 300.0).unwrap();
    tree
}

fn value<'a>(tree: &'a Tree, id: &str) -> &'a str {
    tree.entries[id].node.extra().value.as_deref().unwrap()
}

fn changes(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter(|event| event.kind() == "change")
        .map(|event| event["value"].as_str().unwrap().to_string())
        .collect()
}

fn commit(session: u32, text: &str) -> Vec<(u32, Edit)> {
    vec![
        (session, Edit::Compose(text.into())),
        (session, Edit::Commit(text.into())),
    ]
}

#[test]
fn a_composition_left_open_in_a_field_that_lost_focus_is_committed_there_once() {
    let mut tree = fields(&["first", "second"], "");
    let mut editor = EditorSession::default();
    tree.focus("first");
    let (old, _) = editor.restart(&mut tree, Some("first".into()));
    editor.apply(&mut tree, vec![(old, Edit::Compose("hel".into()))]);
    assert_eq!(tree.ime_display_text().as_deref(), Some("hel"));

    let blurred = tree.focus("second");
    assert_eq!(changes(&tree.blur_events(blurred)), ["hel"]);
    // Queued before the runtime saw the move.
    assert!(
        editor
            .apply(&mut tree, vec![(old, Edit::Compose("hell".into()))])
            .is_empty()
    );
    assert!(editor.stale(&tree));
    let (new, events) = editor.restart(&mut tree, Some("second".into()));
    assert!(events.is_empty());
    // The old connection commits what it holds as the keyboard restarts.
    assert!(
        editor
            .apply(&mut tree, vec![(old, Edit::Commit("hell".into()))])
            .is_empty()
    );
    assert_eq!(value(&tree, "first"), "hel");
    assert_eq!(value(&tree, "second"), "");
    assert_eq!(tree.ime_display_text(), None);

    assert_eq!(changes(&editor.apply(&mut tree, commit(new, "ok"))), ["ok"]);
    assert_eq!(value(&tree, "first"), "hel");
}

#[test]
fn a_new_keyboard_on_the_composing_field_commits_the_composition_there_once() {
    let mut tree = fields(&["field"], "abc");
    let mut editor = EditorSession::default();
    tree.focus("field");
    let (old, _) = editor.restart(&mut tree, Some("field".into()));
    editor.apply(&mut tree, vec![(old, Edit::Compose("hel".into()))]);

    // Its hints change: the editor view restarts on the same field.
    let (new, events) = editor.restart(&mut tree, Some("field".into()));
    assert_eq!(changes(&events), ["abchel"]);
    assert_eq!(tree.ime_display_text(), None, "no composition left drawn");
    assert!(!editor.stale(&tree));
    assert!(
        editor
            .apply(&mut tree, vec![(old, Edit::Commit("hel".into()))])
            .is_empty()
    );
    assert_eq!(
        changes(&editor.apply(&mut tree, commit(new, "x"))),
        ["abchelx"]
    );
}

#[test]
fn closing_the_keyboard_mid_composition_commits_it_in_the_field() {
    let mut tree = fields(&["field"], "abc");
    let mut editor = EditorSession::default();
    tree.focus("field");
    let (old, _) = editor.restart(&mut tree, Some("field".into()));
    editor.apply(&mut tree, vec![(old, Edit::Compose("hel".into()))]);

    // inputMode="none": the editor view is no longer used.
    let (_, events) = editor.restart(&mut tree, None);
    assert_eq!(changes(&events), ["abchel"]);
    assert_eq!(tree.ime_display_text(), None);
    assert!(
        editor
            .apply(&mut tree, vec![(old, Edit::Commit("hel".into()))])
            .is_empty()
    );
    assert_eq!(changes(&tree.type_text("z")), ["abchelz"]);
}

#[test]
fn a_composition_the_tree_dropped_is_not_typed_again_at_the_caret_it_moved() {
    let mut tree = fields(&["field"], "abc");
    let mut editor = EditorSession::default();
    tree.focus("field");
    let (old, _) = editor.restart(&mut tree, Some("field".into()));
    editor.apply(&mut tree, vec![(old, Edit::Compose("hel".into()))]);
    assert!(!editor.stale(&tree));

    // The app moves the caret: the tree drops the composition the keyboard still holds.
    tree.set_text_selection("field", 0, 0, SelectionDirection::None);
    assert!(editor.stale(&tree));
    assert!(editor.apply(&mut tree, commit(old, "hell")).is_empty());
    let (new, events) = editor.restart(&mut tree, Some("field".into()));
    assert!(events.is_empty(), "nothing to commit once dropped");
    assert!(!editor.stale(&tree));
    assert!(
        editor
            .apply(&mut tree, vec![(old, Edit::Commit("hell".into()))])
            .is_empty()
    );
    assert_eq!(value(&tree, "field"), "abc");

    // The new connection's composition starts at the caret: no block is left over.
    assert_eq!(
        changes(&editor.apply(&mut tree, commit(new, "x"))),
        ["xabc"]
    );
}

#[test]
fn a_press_on_the_composing_field_restarts_the_keyboard_without_retyping() {
    let mut tree = fields(&["field"], "abc");
    let mut editor = EditorSession::default();
    tree.focus("field");
    let (old, _) = editor.restart(&mut tree, Some("field".into()));
    editor.apply(&mut tree, vec![(old, Edit::Compose("hel".into()))]);
    let rect = tree.entries["field"].rect;
    tree.pointer_move(rect.x0 + 2.0, (rect.y0 + rect.y1) / 2.0);
    tree.pointer_down();
    tree.pointer_up();
    assert!(editor.stale(&tree));
    let (new, _) = editor.restart(&mut tree, Some("field".into()));
    assert!(
        editor
            .apply(&mut tree, vec![(old, Edit::Commit("hel".into()))])
            .is_empty()
    );
    assert_eq!(value(&tree, "field"), "abc");
    assert_eq!(
        changes(&editor.apply(&mut tree, commit(new, "x"))),
        ["xabc"]
    );
}

#[test]
fn deletes_of_the_current_session_reach_its_field_and_others_do_not() {
    let mut tree = fields(&["field"], "a👍b");
    let mut editor = EditorSession::default();
    tree.focus("field");
    let (old, _) = editor.restart(&mut tree, Some("field".into()));
    let (new, _) = editor.restart(&mut tree, Some("field".into()));
    let delete = |session| {
        vec![(
            session,
            Edit::Delete {
                before: 3,
                after: 0,
                code_points: false,
            },
        )]
    };
    assert!(editor.apply(&mut tree, delete(old)).is_empty());
    assert_eq!(changes(&editor.apply(&mut tree, delete(new))), ["a"]);
}
