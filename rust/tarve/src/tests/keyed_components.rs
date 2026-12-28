//! Keyed components with props, as TSX keys them: wherever markup builds them again (a mapped
//! list, `<For>` rows, a conditional, a region), each keeps its native nodes and its state (focus,
//! typed text, a count) by its key and takes its new props; a changed key starts it anew.
use super::*;

type Item = (u32, String);

/// A row of `label`: an input whose focus and typed text it holds in signals of its own, and a
/// count.
#[component]
fn Entry(label: String) -> impl View {
    let focused = signal(false);
    let typed = signal(String::new());
    view! {
        <Row>
            <Text>{label}</Text>
            <input defaultValue="" onFocus={move || focused.set(true)} onChange={move |next: String| typed.set(next)} />
            <Text>{move || format!("{}:{}", if focused.get() { "focused" } else { "idle" }, typed.get())}</Text>
            <Count />
        </Row>
    }
}

fn items(list: &[(u32, &str)]) -> Vec<Item> {
    list.iter()
        .map(|&(id, label)| (id, label.to_string()))
        .collect()
}

fn texts(node: &Value, out: &mut Vec<String>) {
    if let Some(text) = node["text"].as_str().filter(|text| !text.is_empty()) {
        out.push(text.to_string());
    }
    for child in node["children"].as_array().into_iter().flatten() {
        texts(child, out);
    }
}

/// Entry `index` of the column: its texts, its input's value and its nodes' ids.
fn entry(app: &mut Headless, index: usize) -> (Vec<String>, String, Vec<String>) {
    let document = app.document();
    let node = &document["root"]["children"][0]["children"][index];
    let mut shown = Vec::new();
    texts(node, &mut shown);
    let value = node["children"][1]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let mut ids = vec![app.id_at(&[0, index]).expect("the entry's row")];
    ids.extend((0..4).map(|at| app.id_at(&[0, index, at]).expect("an entry's part")));
    (shown, value, ids)
}

/// Focus on entry `index`'s input, `text` typed into it, its count pressed.
fn use_entry(app: &mut Headless, index: usize, text: &str) {
    app.fire(&[0, index, 1], "onFocus", &[]).unwrap();
    app.fire(&[0, index, 1], "onChange", &[json!(text)])
        .unwrap();
    app.fire(&[0, index, 3], "onClick", &[]).unwrap();
}

/// `list` over entries 1 "a", 2 "b", 3 "c", entry 2 used; then reordered with entry 2 relabelled,
/// entry 2 replaced by entry 4 at its place, and all but entry 1 removed.
fn keyed_list<V: View + 'static>(what: &str, list: impl Fn(Signal<Vec<Item>>) -> V + 'static) {
    let shared = slot::<Vec<Item>>();
    let handle = shared.clone();
    let mut app = Headless::new(
        move || {
            let rows = signal(items(&[(1, "a"), (2, "b"), (3, "c")]));
            handle.set(Some(rows));
            list(rows)
        },
        None,
    );
    let rows = shared.get().expect("the rows");
    use_entry(&mut app, 1, "typed");
    let (shown, value, ids) = entry(&mut app, 1);
    assert_eq!(
        (shown, value.as_str()),
        (
            vec!["b".to_string(), "focused:typed".into(), "count 1".into()],
            "typed"
        ),
        "{what}: entry 2 used"
    );

    rows.set(items(&[(3, "c"), (1, "a"), (2, "b!")]));
    app.advance(Duration::ZERO);
    let (shown, value, moved) = entry(&mut app, 2);
    assert_eq!(
        shown,
        ["b!", "focused:typed", "count 1"],
        "{what}: entry 2 kept its state by its key and took its new label"
    );
    assert_eq!(
        value, "typed",
        "{what}: entry 2's input kept its typed text"
    );
    assert_eq!(moved, ids, "{what}: entry 2's nodes went with its key");
    assert_eq!(
        entry(&mut app, 0).0,
        ["c", "idle:", "count 0"],
        "{what}: entry 3 moved first, unused"
    );

    rows.set(items(&[(3, "c"), (1, "a"), (4, "b!")]));
    app.advance(Duration::ZERO);
    let (shown, value, fresh) = entry(&mut app, 2);
    assert_eq!(
        (shown, value.as_str()),
        (vec!["b!".to_string(), "idle:".into(), "count 0".into()], ""),
        "{what}: key 4 in key 2's place starts anew"
    );
    assert!(
        fresh.iter().all(|id| !ids.contains(id)),
        "{what}: new nodes for key 4: {ids:?} -> {fresh:?}"
    );

    rows.set(items(&[(1, "a")]));
    app.advance(Duration::ZERO);
    let document = app.document();
    assert_eq!(
        document["root"]["children"][0]["children"]
            .as_array()
            .map(Vec::len),
        Some(1),
        "{what}: the removed entries went"
    );
    assert_eq!(entry(&mut app, 0).0, ["a", "idle:", "count 0"]);
}

#[test]
fn keyed_components_in_a_mapped_list_keep_their_state_by_key() {
    keyed_list(
        "map",
        |rows| view! { <Column>{move || rows.get().into_iter().map(|(id, label)| view! { <Entry key={id} label={label} /> }).collect::<Vec<_>>()}</Column> },
    );
}

#[test]
fn keyed_components_in_for_rows_keep_their_state_by_key() {
    keyed_list(
        "For",
        |rows| view! { <Column><For each={move || rows.get()} key={|item: &Item| item.0}>{|item: Item| view! { <Entry key={item.0} label={item.1} /> }}</For></Column> },
    );
}

/// One keyed entry a region builds again: under the same key it keeps its state and takes its new
/// label; under another key, or shown again after a condition left it out, it starts anew.
#[test]
fn a_keyed_component_in_a_region_or_a_conditional_keeps_its_state_by_key() {
    let shared = slot::<(Option<u32>, &'static str)>();
    let handle = shared.clone();
    let mut app = Headless::new(
        move || {
            let item = signal((Some(1), "a"));
            handle.set(Some(item));
            view! {
                <Column>
                    {move || { let (id, label) = item.get(); id.map(|id| view! { <Entry key={id} label={label} /> }) }}
                </Column>
            }
        },
        None,
    );
    let item = shared.get().expect("the item");
    use_entry(&mut app, 0, "typed");
    let (_, _, ids) = entry(&mut app, 0);

    item.set((Some(1), "a!"));
    app.advance(Duration::ZERO);
    let (shown, value, kept) = entry(&mut app, 0);
    assert_eq!(
        (shown, value.as_str()),
        (
            vec!["a!".to_string(), "focused:typed".into(), "count 1".into()],
            "typed"
        )
    );
    assert_eq!(kept, ids, "the same key keeps the nodes");

    item.set((Some(2), "a!"));
    app.advance(Duration::ZERO);
    let (shown, _, fresh) = entry(&mut app, 0);
    assert_eq!(
        shown,
        ["a!", "idle:", "count 0"],
        "another key starts it anew"
    );
    assert!(
        fresh.iter().all(|id| !ids.contains(id)),
        "new nodes for the new key: {ids:?} -> {fresh:?}"
    );

    use_entry(&mut app, 0, "again");
    item.set((None, "a!"));
    app.advance(Duration::ZERO);
    assert_eq!(
        app.document()["root"]["children"][0]["children"]
            .as_array()
            .map(Vec::len),
        Some(0),
        "left out"
    );
    item.set((Some(2), "a!"));
    app.advance(Duration::ZERO);
    assert_eq!(
        entry(&mut app, 0).0,
        ["a!", "idle:", "count 0"],
        "shown again: a new instance, as TSX mounts it again"
    );
}
