//! A controlled field whose app answers late (it sends back the count of the user's edits it had
//! seen, `NodeExtra::seen_edits`, `seenEdits` in JSON and on the wire): what the user typed
//! meanwhile stays, with its caret and selection, and the change of the latest edit takes it to the
//! app. A value without a count (a host older than the count, or one the app sets of its own
//! accord) is shown as it comes.
use super::*;

fn answer(kind: &str, value: &str, seen: Option<u32>, max_length: Option<usize>) -> Node {
    let mut field = node(
        "field",
        kind,
        json!({"width":240,"height":80,"fontSize":14,"userSelect":"text"}),
        vec![],
    );
    let extra = field.extra_mut();
    extra.value = Some(value.into());
    extra.seen_edits = seen;
    extra.max_length = max_length;
    holding(field)
}

/// The window root holding `field` as it is (`root` writes its children as JSON, which leaves
/// `seen_edits` out).
fn holding(field: Node) -> Node {
    let mut root = root(vec![]);
    root.children.push(field);
    root
}

/// The `change`s among `events`: each value and its count of edits.
fn changes(events: &[Event]) -> Vec<(String, Option<u32>)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Change(change) => Some((change.value.clone(), change.edits)),
            _ => None,
        })
        .collect()
}

fn selection(tree: &Tree) -> (usize, usize) {
    tree.accessibility_text_selection("field").unwrap()
}

#[test]
fn an_answer_to_an_earlier_edit_keeps_the_letters_typed_since() {
    let mut tree = editor_tree("input", "");
    assert_eq!(changes(&tree.type_text("a")), [("a".into(), Some(1))]);
    assert_eq!(changes(&tree.type_text("b")), [("ab".into(), Some(2))]);
    // The app upper-cases "a" while "b" is already in the field.
    tree.update(answer("input", "A", Some(1), None));
    assert_eq!(
        field_value(&tree),
        "ab",
        "the b typed after the answered edit stays"
    );
    assert_eq!(selection(&tree), (2, 2));
    tree.type_text("c");
    tree.update(answer("input", "AB", Some(2), None));
    assert_eq!(field_value(&tree), "abc");
    tree.update(answer("input", "ABC", Some(3), None));
    assert_eq!(
        field_value(&tree),
        "ABC",
        "the answer to the latest edit shows"
    );
    assert_eq!(selection(&tree), (3, 3));
    assert_eq!(changes(&tree.type_text("d")), [("ABCd".into(), Some(4))]);
}

#[test]
fn a_value_without_a_count_shows_as_it_comes() {
    let mut tree = editor_tree("input", "");
    tree.type_text("a");
    tree.type_text("b");
    tree.update(answer("input", "A", None, None));
    assert_eq!(
        field_value(&tree),
        "A",
        "an older host's value, or the app's own (a reset), wins"
    );
}

#[test]
fn a_json_host_sends_its_count_as_seen_edits() {
    let mut tree = editor_tree("input", "");
    tree.type_text("a");
    tree.type_text("b");
    let field: Node = serde_json::from_value(json!({"id":"field","kind":"input","value":"A",
        "seenEdits":1,"children":[],"style":{"width":240,"height":80,"fontSize":14,"userSelect":"text"}}))
    .unwrap();
    tree.update(holding(field));
    assert_eq!(field_value(&tree), "ab");
    assert_eq!(selection(&tree), (2, 2));
}

/// A whole tree's counts go beside it, by id (`seenEditsById`), and reach its fields.
#[test]
fn a_full_update_sends_its_counts_beside_the_tree() {
    let mut tree = editor_tree("input", "");
    tree.type_text("a");
    tree.type_text("b");
    let root = serde_json::to_value(answer("input", "A", None, None)).unwrap();
    let text = json!({"type":"update","root":root,"seenEditsById":{"field":1}}).to_string();
    let Ok(crate::protocol::Command::Update { root }) =
        crate::protocol::Command::from_json(text.as_bytes())
    else {
        panic!("an update");
    };
    tree.update(*root);
    assert_eq!(field_value(&tree), "ab");
    assert_eq!(selection(&tree), (2, 2));
}

#[test]
fn a_refused_or_cut_edit_waits_for_the_answer_to_the_latest() {
    // Refused: the app keeps "x" whatever is typed.
    let mut tree = editor_tree("input", "x");
    tree.key("End");
    tree.type_text("a");
    tree.type_text("b");
    tree.update(answer("input", "x", Some(1), None));
    assert_eq!(field_value(&tree), "xab");
    tree.update(answer("input", "x", Some(2), None));
    assert_eq!(
        field_value(&tree),
        "x",
        "the refusal of the latest edit shows"
    );
    assert_eq!(selection(&tree), (1, 1));
    // Cut to three characters by the app (no maxLength in native).
    let mut tree = editor_tree("textarea", "");
    for letter in ["a", "b", "c", "d", "e"] {
        tree.type_text(letter);
    }
    tree.update(answer("textarea", "abc", Some(4), None));
    assert_eq!(field_value(&tree), "abcde");
    tree.update(answer("textarea", "abc", Some(5), None));
    assert_eq!(field_value(&tree), "abc");
    assert_eq!(selection(&tree), (3, 3));
}

#[test]
fn a_selection_made_after_the_answered_edit_stays() {
    let mut tree = editor_tree("input", "");
    tree.type_text("ab");
    tree.key("ShiftArrowLeft");
    tree.update(answer("input", "", Some(0), None));
    assert_eq!(field_value(&tree), "ab");
    assert_eq!(
        selection(&tree),
        (2, 1),
        "anchor and caret as the user left them"
    );
}

#[test]
fn paste_number_and_undo_count_as_edits() {
    let mut tree = editor_tree("input", "");
    tree.insert_text("pasted");
    tree.type_text("!");
    tree.update(answer("input", "PASTED", Some(1), None));
    assert_eq!(field_value(&tree), "pasted!");
    assert_eq!(changes(&tree.key("Undo")), [("pasted".into(), Some(3))]);
    tree.update(answer("input", "PASTED!", Some(2), None));
    assert_eq!(
        field_value(&tree),
        "pasted",
        "the undo came after the answered edit"
    );

    let mut field: Node = serde_json::from_value(json!({"id":"field","kind":"input",
        "inputType":"number","value":"","children":[],
        "style":{"width":240,"height":80,"fontSize":14,"userSelect":"text"}}))
    .unwrap();
    let mut tree = Tree::new(root(vec![field.clone()]));
    tree.compute(300.0, 120.0).unwrap();
    tree.focus("field");
    tree.type_text("1");
    tree.type_text("2");
    field.extra_mut().value = Some("1".into());
    field.extra_mut().seen_edits = Some(1);
    tree.update(holding(field));
    assert_eq!(field_value(&tree), "12");
}

#[test]
fn an_answer_during_a_composition_moves_it_instead_of_dropping_it() {
    let mut tree = editor_tree("input", "");
    tree.type_text("a");
    tree.ime_preedit("field", "か", None);
    // The answer to "a" (nothing typed since: the composition is no edit yet) comes mid-way.
    tree.update(answer("input", "A", Some(1), None));
    assert_eq!(field_value(&tree), "A");
    assert!(tree.ime_active(), "the composition goes on over the answer");
    let events = tree.ime_commit("field", "漢");
    assert_eq!(changes(&events), [("A漢".into(), Some(2))]);
    // A stale answer during a composition leaves both alone.
    tree.ime_preedit("field", "じ", None);
    tree.update(answer("input", "A", Some(1), None));
    assert_eq!(field_value(&tree), "A漢");
    assert!(tree.ime_active());
    assert_eq!(
        changes(&tree.ime_commit("field", "字")),
        [("A漢字".into(), Some(3))]
    );
}

#[test]
fn a_count_goes_with_the_field_not_the_id() {
    let mut tree = editor_tree("input", "");
    tree.type_text("a");
    tree.update(root(vec![]));
    let mut field = node(
        "field",
        "input",
        json!({"width":240,"height":80,"fontSize":14,"userSelect":"text"}),
        vec![],
    );
    field.extra_mut().value = Some("new".into());
    tree.update(root(vec![field]));
    tree.focus("field");
    tree.key("End");
    assert_eq!(changes(&tree.type_text("x")), [("newx".into(), Some(1))]);
}
