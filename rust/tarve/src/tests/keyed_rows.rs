//! Keyed rows: items that change under the same key, keys given more than once, rows whose build
//! panics, rows that start or stop keeping state, lists in content that runs again.
#![allow(non_snake_case)]
use super::*;

fn all_texts(node: &Value, out: &mut Vec<String>) {
    if let Some(text) = node["text"].as_str().filter(|text| !text.is_empty()) {
        out.push(text.to_string());
    }
    for child in node["children"].as_array().into_iter().flatten() {
        all_texts(child, out);
    }
}

fn texts_of(app: &mut Headless) -> Vec<String> {
    let document = app.document();
    let mut out = Vec::new();
    all_texts(&document["root"], &mut out);
    out
}

type Pair = (u32, &'static str);
type Named = (u32, String);
type Flagged = (u32, &'static str, bool);
type Flag = (u32, String, bool);
type Measured = (u32, f64);

thread_local! {
    static ROW_EFFECT_RUNS: Cell<u32> = const { Cell::new(0) };
    static EQ_PANICS: Cell<bool> = const { Cell::new(false) };
    static REGION_RUNS: Cell<u32> = const { Cell::new(0) };
}

/// Duplicate keys in a `<For>`: an unrelated change keeps each copy's state on its own row.
#[test]
fn for_duplicate_keys_keep_each_copys_state() {
    let items = slot::<Vec<Pair>>();
    let shared = items.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(vec![(1, "a"), (1, "b"), (2, "c")]);
            shared.set(Some(now));
            view! { <Column><For each={move || now.get()} key={|item: &Pair| item.0}>{move |item: Pair| view! { <Row><Text>{item.1}</Text><Count /></Row> }}</For></Column> }
        },
        None,
    );
    app.fire(&[0, 1, 1], "onClick", &[]).unwrap();
    app.fire(&[0, 1, 1], "onClick", &[]).unwrap();
    let before = texts_of(&mut app);
    let ids: Vec<String> = (0..3).map(|at| app.id_at(&[0, at]).unwrap()).collect();
    let _ = app.commands();
    items
        .get()
        .unwrap()
        .set(vec![(1, "a"), (1, "b"), (2, "c!")]);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    let after = texts_of(&mut app);
    let now: Vec<String> = (0..3).map(|at| app.id_at(&[0, at]).unwrap()).collect();
    assert_eq!(
        after,
        ["a", "count 0", "b", "count 2", "c!", "count 0"],
        "before {before:?}; row nodes before {ids:?} after {now:?}; created/removed {:?}",
        structure(&commands)
    );
}

/// Duplicate keys in a List: an unrelated change shows what a fresh mount shows.
#[test]
fn list_duplicate_keys_show_their_items() {
    let list = |items: Signal<Vec<Named>>| move || view! { <List<Named> items={items} keyForItem={|item: &Named, _| f64::from(item.0)} renderItem={move |item: Named| view! { <Text>{item.1}</Text> }} /> };
    let items = signal(vec![
        (1u32, "x".to_string()),
        (1, "y".to_string()),
        (2, "z".to_string()),
    ]);
    let mut app = Headless::new(list(items), None);
    let first = texts_of(&mut app);
    items.set(vec![
        (1, "x".to_string()),
        (1, "y".to_string()),
        (2, "z!".to_string()),
    ]);
    app.advance(Duration::ZERO);
    let after = texts_of(&mut app);
    let fresh = texts_of(&mut Headless::new(list(signal(items.get())), None));
    assert_eq!(
        after, fresh,
        "List, duplicate key 1, only z changed; first mount {first:?}"
    );
}

fn named(items: &[(u32, &str)]) -> Vec<Named> {
    items
        .iter()
        .map(|&(id, name)| (id, name.to_string()))
        .collect()
}

/// Items whose key 1 is given more than once set on a mount of `list` one after another (another
/// item changed, each copy changed, moved, a copy gone, copies added): what it shows after each,
/// beside what a fresh mount of the same items shows.
fn against_fresh<V: View + 'static>(
    list: impl Fn(Signal<Vec<Named>>) -> V + Clone + 'static,
) -> Vec<(Vec<String>, Vec<String>)> {
    let steps = [
        named(&[(1, "x"), (1, "y"), (2, "z")]),
        named(&[(1, "x"), (1, "y"), (2, "z!")]),
        named(&[(1, "x!"), (1, "y"), (2, "z!")]),
        named(&[(1, "x!"), (1, "y!"), (2, "z!")]),
        named(&[(2, "z!"), (1, "y!"), (1, "x!")]),
        named(&[(1, "x!"), (2, "z!")]),
        named(&[(1, "w"), (1, "x!"), (2, "z!"), (1, "v")]),
    ];
    let items = signal(steps[0].clone());
    let mounted = list.clone();
    let mut app = Headless::new(move || mounted(items), None);
    steps[1..]
        .iter()
        .map(|step| {
            items.set(step.clone());
            app.advance(Duration::ZERO);
            let (list, step) = (list.clone(), signal(step.clone()));
            (
                texts_of(&mut app),
                texts_of(&mut Headless::new(move || list(step), None)),
            )
        })
        .collect()
}

fn assert_like_fresh(what: &str, seen: Vec<(Vec<String>, Vec<String>)>) {
    let (shown, fresh): (Vec<_>, Vec<_>) = seen.into_iter().unzip();
    assert_eq!(
        shown, fresh,
        "{what}: what each step shows, beside a fresh mount of its items"
    );
}

#[test]
fn duplicate_keys_show_what_a_fresh_mount_shows() {
    assert_like_fresh(
        "For",
        against_fresh(
            |items| view! { <Column><For each={move || items.get()} key={|item: &Named| item.0}>{|item: Named| view! { <Text>{item.1}</Text> }}</For></Column> },
        ),
    );
    assert_like_fresh(
        "List",
        against_fresh(
            |items| view! { <List<Named> items={items} keyForItem={|item: &Named, _| f64::from(item.0)} renderItem={move |item: Named| view! { <Text>{item.1}</Text> }} /> },
        ),
    );
    assert_like_fresh(
        "VirtualList",
        against_fresh(
            |items| view! { <VirtualList<Named> items={move || items.get()} itemHeight={24} height={600} keyForItem={|item: &Named, _| f64::from(item.0)} renderItem={|item: Named, _| view! { <Text>{item.1}</Text> }} /> },
        ),
    );
    assert_like_fresh(
        "Overflow",
        against_fresh(
            |items| view! { <Overflow<Named> items={move || items.get()} itemKey={|item: &Named, _| f64::from(item.0)} renderItem={|item: Named, _| view! { <Text>{item.1}</Text> }} /> },
        ),
    );
    assert_like_fresh(
        "Table",
        against_fresh(|items| {
            let columns = vec![TableColumn::new("name", "Name").render(|row: &Todo, _| {
                let name = row.name.clone();
                view! { <Text>{name}</Text> }
            })];
            let data = move || {
                items
                    .get()
                    .into_iter()
                    .map(|(id, name)| Todo {
                        id: f64::from(id),
                        name,
                    })
                    .collect::<Vec<_>>()
            };
            view! { <Table<Todo> columns={columns} data={data} rowKey={|row: &Todo, _| row.id} /> }
        }),
    );
}

#[allow(dead_code)]
mod todo_rows {
    crate::options! {
        #[derive(Clone, Debug, PartialEq)]
        pub struct Todo { pub id: f64, pub name: String }
    }
}
use todo_rows::Todo;

impl crate::components::Record for Todo {
    fn field(&self, key: &str) -> crate::components::CellValue<'_> {
        match key {
            "name" => (&self.name).into(),
            _ => crate::components::CellValue::None,
        }
    }
}

/// Duplicate keys in a Table: an unrelated change shows what a fresh mount shows.
#[test]
fn table_duplicate_keys_show_their_rows() {
    let table = |data: Signal<Vec<Todo>>| {
        move || {
            let columns = vec![TableColumn::new("name", "Name").render(|row: &Todo, _| {
                let name = row.name.clone();
                view! { <Text>{name}</Text> }
            })];
            view! { <Table<Todo> columns={columns} data={data} rowKey={|row: &Todo, _| row.id} /> }
        }
    };
    let todo = |id: f64, name: &str| Todo {
        id,
        name: name.to_string(),
    };
    let data = signal(vec![todo(1.0, "x"), todo(1.0, "y"), todo(2.0, "z")]);
    let mut app = Headless::new(table(data), None);
    let first = texts_of(&mut app);
    data.set(vec![todo(1.0, "x"), todo(1.0, "y"), todo(2.0, "z!")]);
    app.advance(Duration::ZERO);
    let after = texts_of(&mut app);
    let fresh = texts_of(&mut Headless::new(table(signal(data.get())), None));
    assert_eq!(
        after, fresh,
        "Table, duplicate key 1, only z changed; first mount {first:?}"
    );
}

/// A row panicking as it builds again (the app reports it): the other rows keep their state, the
/// rows' effects run once each, nothing stays alive.
#[test]
fn a_row_panicking_as_it_builds_again_leaves_the_other_rows() {
    let items = slot::<Vec<Flagged>>();
    let tick = slot::<u32>();
    let (shared, shared_tick) = (items.clone(), tick.clone());
    let errors = Rc::new(Cell::new(0u32));
    let heard = errors.clone();
    let mut app = Headless::reporting(
        move || {
            let now = signal(vec![(1, "a", false), (2, "b", false), (3, "c", false)]);
            let ticks = signal(0u32);
            shared.set(Some(now));
            shared_tick.set(Some(ticks));
            view! { <Column>
                <For each={move || now.get()} key={|item: &Flagged| item.0}>{move |item: Flagged| {
                    assert!(!item.2, "row {} panics", item.0);
                    effect(move || {
                        let _ = ticks.get();
                        ROW_EFFECT_RUNS.with(|n| n.set(n.get() + 1));
                    });
                    view! { <Row><Text>{item.1}</Text><Count /></Row> }
                }}</For>
                <Button onClick={move |_| now.set(vec![(1, "a", true), (2, "b", false), (3, "c", false)])}>"boom"</Button>
            </Column> }
        },
        move |_| heard.set(heard.get() + 1),
    );
    let (items, ticks) = (items.get().unwrap(), tick.get().unwrap());
    app.fire(&[0, 2, 1], "onClick", &[]).unwrap();
    items.set(vec![(1, "a1", false), (2, "b", false), (3, "c", false)]);
    app.advance(Duration::ZERO);
    let alive = (live_nodes(), crate::testing::live_elements());
    app.fire(&[0, 3], "onClick", &[]).unwrap();
    let reported = errors.get();
    items.set(vec![(1, "a2", false), (2, "b", false), (3, "c", false)]);
    app.advance(Duration::ZERO);
    let shown = texts_of(&mut app);
    ROW_EFFECT_RUNS.with(|n| n.set(0));
    ticks.set(1);
    app.advance(Duration::ZERO);
    let runs = ROW_EFFECT_RUNS.with(Cell::get);
    let now = (live_nodes(), crate::testing::live_elements());
    assert_eq!(
        (reported, shown, runs, now),
        (
            1,
            ["a2", "count 0", "b", "count 0", "c", "count 1", "boom"]
                .map(String::from)
                .to_vec(),
            3,
            alive
        ),
        "(reported, shown, row effect runs on one tick, (reactive nodes, elements) alive)"
    );
}

#[derive(Clone, Debug)]
struct Touchy(u32, &'static str);

impl PartialEq for Touchy {
    fn eq(&self, other: &Self) -> bool {
        assert!(!EQ_PANICS.with(Cell::get), "eq panics");
        self.0 == other.0 && self.1 == other.1
    }
}

/// An item whose PartialEq panics once (the app reports it): the list keeps its rows' state and
/// nothing stays alive.
#[test]
fn a_panicking_eq_leaves_the_rows() {
    let items = slot::<Vec<Pair>>();
    let shared = items.clone();
    let errors = Rc::new(Cell::new(0u32));
    let heard = errors.clone();
    let mut app = Headless::reporting(
        move || {
            let now = signal(vec![(1, "a"), (2, "b"), (3, "c")]);
            shared.set(Some(now));
            view! { <Column>
                <For each={move || now.get().into_iter().map(|(id, name)| Touchy(id, name)).collect::<Vec<_>>()} key={|item: &Touchy| item.0}>{move |item: Touchy| view! { <Row><Text>{item.1}</Text><Count /></Row> }}</For>
                <Button onClick={move |_| {
                    EQ_PANICS.with(|on| on.set(true));
                    now.set(vec![(1, "a!"), (2, "b"), (3, "c")]);
                }}>"boom"</Button>
            </Column> }
        },
        move |_| heard.set(heard.get() + 1),
    );
    let items = items.get().unwrap();
    app.fire(&[0, 2, 1], "onClick", &[]).unwrap();
    items.set(vec![(1, "a1"), (2, "b"), (3, "c")]);
    app.advance(Duration::ZERO);
    let alive = (live_nodes(), crate::testing::live_elements());
    app.fire(&[0, 3], "onClick", &[]).unwrap();
    EQ_PANICS.with(|on| on.set(false));
    let reported = errors.get();
    items.set(vec![(1, "a2"), (2, "b"), (3, "c")]);
    app.advance(Duration::ZERO);
    let shown = texts_of(&mut app);
    let now = (live_nodes(), crate::testing::live_elements());
    assert_eq!(
        (reported, shown, now),
        (
            1,
            ["a2", "count 0", "b", "count 0", "c", "count 1", "boom"]
                .map(String::from)
                .to_vec(),
            alive
        ),
        "(reported, shown, (reactive nodes, elements) alive)"
    );
}

/// A List row panicking as it renders again (the app reports it): the other rows keep their state
/// and nothing stays alive.
#[test]
fn a_list_row_panicking_as_it_renders_again_leaves_the_other_rows() {
    let start = |a: &str, boom: bool| {
        vec![
            (1u32, a.to_string(), boom),
            (2, "b".to_string(), false),
            (3, "c".to_string(), false),
        ]
    };
    let items = signal(start("a", false));
    let errors = Rc::new(Cell::new(0u32));
    let heard = errors.clone();
    let boom = start("a", true);
    let mut app = Headless::reporting(
        move || {
            view! { <Column>
                <List<Flag> items={items} keyForItem={|item: &Flag, _| f64::from(item.0)} renderItem={move |item: Flag| {
                    assert!(!item.2, "row {} panics", item.0);
                    view! { <Row><Text>{item.1}</Text><Count /></Row> }
                }} />
                <Button onClick={move |_| items.set(boom.clone())}>"boom"</Button>
            </Column> }
        },
        move |_| heard.set(heard.get() + 1),
    );
    app.fire(&[0, 0, 0, 2, 0, 1], "onClick", &[]).unwrap();
    items.set(start("a1", false));
    app.advance(Duration::ZERO);
    let alive = (live_nodes(), crate::testing::live_elements());
    app.fire(&[0, 1], "onClick", &[]).unwrap();
    let reported = errors.get();
    items.set(start("a2", false));
    app.advance(Duration::ZERO);
    let shown = texts_of(&mut app);
    let now = (live_nodes(), crate::testing::live_elements());
    assert_eq!(
        (reported, shown, now),
        (
            1,
            ["a2", "count 0", "b", "count 0", "c", "count 1", "boom"]
                .map(String::from)
                .to_vec(),
            alive
        ),
        "(reported, shown, (reactive nodes, elements) alive)"
    );
}

/// Items holding NaN (never equal to themselves) set again: no hang, no commands, state kept.
#[test]
fn nan_items_neither_hang_nor_send_commands() {
    let items = slot::<Vec<Measured>>();
    let shared = items.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(vec![(1, f64::NAN), (2, 1.0)]);
            shared.set(Some(now));
            view! { <Column><For each={move || now.get()} key={|item: &Measured| item.0}>{move |item: Measured| {
                let shown = format!("{}", item.1);
                view! { <Row><Text>{shown}</Text><Count /></Row> }
            }}</For></Column> }
        },
        None,
    );
    app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
    let _ = app.commands();
    let items = items.get().unwrap();
    for _ in 0..3 {
        items.set(vec![(1, f64::NAN), (2, 1.0)]);
        app.advance(Duration::ZERO);
    }
    let commands = app.commands();
    let shown = texts_of(&mut app);
    assert_eq!(
        (shown, commands.len()),
        (
            ["NaN", "count 1", "1", "count 0"]
                .map(String::from)
                .to_vec(),
            0
        ),
        "{commands:?}"
    );
}

/// Two thousand changes and moves of rows holding a region, a `<For>`, Tabs and an open Modal:
/// nothing stays alive, a region runs once per row, the moved row keeps its count.
#[test]
fn thousands_of_row_changes_with_nested_content_leak_nothing() {
    let items = slot::<Vec<Named>>();
    let global = slot::<u32>();
    let (shared, shared_global) = (items.clone(), global.clone());
    let mut app = Headless::new(
        move || {
            let now = signal(vec![
                (1, "a".to_string()),
                (2, "b".to_string()),
                (3, "c".to_string()),
            ]);
            let g = signal(0u32);
            shared.set(Some(now));
            shared_global.set(Some(g));
            view! { <Column><For each={move || now.get()} key={|item: &Named| item.0}>{move |item: Named| view! { <Row>
                <Text>{item.1}</Text>
                <Count />
                <Column>{move || {
                    REGION_RUNS.with(|n| n.set(n.get() + 1));
                    let value = g.get();
                    view! { <Text>{value}</Text> }
                }}</Column>
                <For each={vec![10u32, 20]} key={|inner: &u32| *inner}>{move |inner: u32| view! { <Text>{inner}</Text> }}</For>
                <Tabs value="a" items={[{ value: "a", label: "A", content: move || view! { <input defaultValue="x" /> } }]} />
                <Modal open={true} title="T"><input defaultValue="y" /></Modal>
            </Row> }}</For></Column> }
        },
        None,
    );
    app.fire(&[0, 1, 1], "onClick", &[]).unwrap();
    let (items, g) = (items.get().unwrap(), global.get().unwrap());
    let change = |app: &mut Headless, step: usize| {
        let mut next = vec![
            (1, format!("a{step}")),
            (2, "b".to_string()),
            (3, format!("c{}", step % 3)),
        ];
        if step % 2 == 1 {
            next.reverse();
        }
        items.set(next);
        app.advance(Duration::ZERO);
        let _ = app.commands();
    };
    for step in 0..10 {
        change(&mut app, step);
    }
    let before = (live_nodes(), crate::testing::live_elements());
    for step in 10..2010 {
        change(&mut app, step);
    }
    let after = (live_nodes(), crate::testing::live_elements());
    REGION_RUNS.with(|n| n.set(0));
    g.set(7);
    app.advance(Duration::ZERO);
    let region_runs = REGION_RUNS.with(Cell::get);
    let shown = texts_of(&mut app);
    let counted = shown
        .iter()
        .filter(|text| text.as_str() == "count 1")
        .count();
    assert_eq!(
        (after, region_runs, counted),
        (before, 3, 1),
        "(alive, region runs on one change, rows showing count 1); shown {shown:?}"
    );
}

type Toggled = (u32, bool);

/// Types into the field at `field`, then makes the row of key 1 hold a Count and no more: whether
/// its row and field kept their nodes and the field what was typed, each time.
fn toggles(
    app: &mut Headless,
    items: Signal<Vec<Toggled>>,
    row: &[usize],
    field: &[usize],
) -> Vec<(bool, bool, bool, bool)> {
    let held = |id: &str| {
        dom::with(|dom| {
            dom.key_of(id)
                .and_then(|key| dom.get(key))
                .and_then(|el| el.compiled.as_ref())
                .and_then(|compiled| compiled.value().cloned())
        })
    };
    let (row_id, field_id) = (app.id_at(row).unwrap(), app.id_at(field).unwrap());
    app.send(
        Event::Change(TextValue {
            id: field_id.clone(),
            value: "typed".into(),
            edits: None,
        }),
        false,
    );
    let _ = app.commands();
    let mut seen = vec![(
        false,
        true,
        true,
        held(&field_id).as_deref() == Some("typed"),
    )];
    for flag in [true, false] {
        items.set(vec![(1, flag), (2, false)]);
        app.advance(Duration::ZERO);
        let _ = app.commands();
        let now = app.id_at(field).unwrap();
        seen.push((
            flag,
            app.id_at(row).as_deref() == Some(row_id.as_str()),
            now == field_id,
            held(&now).as_deref() == Some("typed"),
        ));
    }
    seen
}

/// A `<For>` row whose item change makes it hold a component (state) for the first time, then no
/// more: its row and field keep their nodes and the typed text.
#[test]
fn a_row_starting_to_keep_state_keeps_its_nodes() {
    let items = signal(vec![(1u32, false), (2, false)]);
    let mut app = Headless::new(
        move || view! { <Column><For each={items} key={|item: &Toggled| item.0}>{move |item: Toggled| view! { <Row><input defaultValue="x" />{item.1.then(|| view! { <Count /> })}</Row> }}</For></Column> },
        None,
    );
    let seen = toggles(&mut app, items, &[0, 0], &[0, 0, 0]);
    assert_eq!(
        seen,
        vec![
            (false, true, true, true),
            (true, true, true, true),
            (false, true, true, true)
        ],
        "(flag, row node kept, field node kept, typed text shown)"
    );
}

/// The same in a List row.
#[test]
fn a_list_row_starting_to_keep_state_keeps_its_nodes() {
    let items = signal(vec![(1u32, false), (2, false)]);
    let mut app = Headless::new(
        move || view! { <List<Toggled> items={items} keyForItem={|item: &Toggled, _| f64::from(item.0)} renderItem={move |item: Toggled| view! { <Row><input defaultValue="x" />{item.1.then(|| view! { <Count /> })}</Row> }} /> },
        None,
    );
    let seen = toggles(&mut app, items, &[0, 0, 0, 0], &[0, 0, 0, 0, 0]);
    assert_eq!(
        seen,
        vec![
            (false, true, true, true),
            (true, true, true, true),
            (false, true, true, true)
        ],
        "(flag, row node kept, field node kept, typed text shown)"
    );
}

/// A List in a region: the region's run keeps every row's nodes and its component's state.
#[test]
fn a_list_in_a_region_keeps_its_rows_over_the_regions_run() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Column><Text>{run}</Text><List<Named> items={vec![(1u32, "a".to_string()), (2, "b".to_string())]} keyForItem={|item: &Named, _| f64::from(item.0)} renderItem={move |item: Named| view! { <Row><Text>{item.1}</Text><Count /></Row> }} /></Column> }
            }}</Column> }
        },
        None,
    );
    app.fire(&[0, 0, 1, 0, 1, 0, 1], "onClick", &[]).unwrap();
    let before = texts_of(&mut app);
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    let shown = texts_of(&mut app);
    assert_eq!(
        (shown, structure(&commands)),
        (
            ["1", "a", "count 0", "b", "count 1"]
                .map(String::from)
                .to_vec(),
            (vec![], vec![])
        ),
        "(shown, nodes made again and removed); before {before:?}"
    );
}

/// Where the `nth` node showing `text` is, from the root.
fn path_of(app: &mut Headless, text: &str, nth: usize) -> Vec<usize> {
    fn find(node: &Value, text: &str, nth: &mut usize, at: &mut Vec<usize>) -> bool {
        if node["text"].as_str() == Some(text) {
            if *nth == 0 {
                return true;
            }
            *nth -= 1;
        }
        for (index, child) in node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            at.push(index);
            if find(child, text, nth, at) {
                return true;
            }
            at.pop();
        }
        false
    }
    let document = app.document();
    let (mut nth, mut at) = (nth, Vec::new());
    assert!(
        find(&document["root"], text, &mut nth, &mut at),
        "no {text:?} shown"
    );
    at
}

/// A Table in a region: the region's run keeps every row's nodes and its cells' state.
#[test]
fn a_table_in_a_region_keeps_its_rows_over_the_regions_run() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                let columns = vec![TableColumn::new("name", "Name").render(|row: &Todo, _| {
                    let name = row.name.clone();
                    view! { <Row><Text>{name}</Text><Count /></Row> }
                })];
                let data = vec![Todo { id: 1.0, name: "a".to_string() }, Todo { id: 2.0, name: "b".to_string() }];
                view! { <Column><Text>{run}</Text><Table<Todo> columns={columns} data={data} rowKey={|row: &Todo, _| row.id} /></Column> }
            }}</Column> }
        },
        None,
    );
    let at = path_of(&mut app, "count 0", 1);
    app.fire(&at, "onClick", &[]).unwrap();
    let before = texts_of(&mut app);
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    let shown = texts_of(&mut app);
    assert_eq!(
        (shown, structure(&commands)),
        (
            ["1", "Name", "a", "count 0", "b", "count 1"]
                .map(String::from)
                .to_vec(),
            (vec![], vec![])
        ),
        "(shown, nodes made again and removed); before {before:?}"
    );
}

/// A List in a `<For>` row built again: the row's build keeps the List's rows' nodes and their
/// components' state.
#[test]
fn a_list_in_a_row_built_again_keeps_its_rows() {
    let items = signal(vec![(1u32, "x".to_string())]);
    let mut app = Headless::new(
        move || {
            view! { <Column><For each={items} key={|item: &Named| item.0}>{|item: Named| view! { <Column>
                <Text>{item.1}</Text>
                <List<Named> items={vec![(1u32, "a".to_string()), (2, "b".to_string())]} keyForItem={|item: &Named, _| f64::from(item.0)} renderItem={move |item: Named| view! { <Row><Text>{item.1}</Text><Count /></Row> }} />
            </Column> }}</For></Column> }
        },
        None,
    );
    let at = path_of(&mut app, "count 0", 1);
    app.fire(&at, "onClick", &[]).unwrap();
    let before = texts_of(&mut app);
    let _ = app.commands();
    items.set(vec![(1, "x!".to_string())]);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    let shown = texts_of(&mut app);
    assert_eq!(
        (shown, structure(&commands)),
        (
            ["x!", "a", "count 0", "b", "count 1"]
                .map(String::from)
                .to_vec(),
            (vec![], vec![])
        ),
        "(shown, nodes made again and removed); before {before:?}"
    );
}

/// Two `<For>`s in one region with the same keys: item changes and runs of the region around keep
/// each list's rows and state apart, and the region's run makes no node again.
#[test]
fn two_lists_in_a_region_keep_their_rows_apart() {
    let items = slot::<(Vec<Pair>, Vec<Pair>)>();
    let tick = slot::<u32>();
    let (shared, shared_tick) = (items.clone(), tick.clone());
    let mut app = Headless::new(
        move || {
            let now = signal((vec![(1, "a1"), (2, "a2")], vec![(1, "b1"), (2, "b2")]));
            let runs = signal(0u32);
            shared.set(Some(now));
            shared_tick.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Row>
                    <Text>{run}</Text>
                    <For each={move || now.get().0} key={|item: &Pair| item.0}>{move |item: Pair| view! { <Row><Text>{item.1}</Text><Count /></Row> }}</For>
                    <For each={move || now.get().1} key={|item: &Pair| item.0}>{move |item: Pair| view! { <Row><Text>{item.1}</Text><Count /></Row> }}</For>
                </Row> }
            }}</Column> }
        },
        None,
    );
    app.fire(&[0, 0, 1, 1], "onClick", &[]).unwrap();
    app.fire(&[0, 0, 4, 1], "onClick", &[]).unwrap();
    app.fire(&[0, 0, 4, 1], "onClick", &[]).unwrap();
    let (items, runs) = (items.get().unwrap(), tick.get().unwrap());
    items.set((vec![(1, "a1!"), (2, "a2")], vec![(1, "b1"), (2, "b2")]));
    app.advance(Duration::ZERO);
    let _ = app.commands();
    runs.set(1);
    app.advance(Duration::ZERO);
    let rerun = app.commands();
    items.set((vec![(1, "a1!"), (2, "a2")], vec![(1, "b1"), (2, "b2!")]));
    app.advance(Duration::ZERO);
    let _ = app.commands();
    runs.set(2);
    app.advance(Duration::ZERO);
    let shown = texts_of(&mut app);
    assert_eq!(
        (shown, structure(&rerun)),
        (
            [
                "2", "a1!", "count 1", "a2", "count 0", "b1", "count 0", "b2!", "count 2"
            ]
            .map(String::from)
            .to_vec(),
            (vec![], vec![])
        ),
        "(shown, nodes made again and removed by the region's run)"
    );
}
