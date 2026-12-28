//! Hot reload in an app without a window: a view as built takes what `__hot!` finds between its
//! source as built and as saved (what `tarve dev` sends), keeping its signals and handlers.
//! `cargo test -p tarve --features hot,testing --test hot`.
#![cfg(all(feature = "hot", feature = "testing"))]
#![allow(non_snake_case)]

use serde_json::Value;
use std::time::Duration;
use tarve::__private::hot::testing as hot;
use tarve::prelude::*;
use tarve::testing::Headless;
use tarve_macros::__hot;

/// Sends `plan` to the app's outermost view, then lets the app commit.
fn edit(app: &mut Headless, plan: &str) -> Result<(), String> {
    let (file, line, column) = hot::first_view().expect("a view ran");
    let result = hot::apply(file, line, column, plan);
    app.advance(Duration::ZERO);
    result
}

fn find<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
    if node["id"] == id {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| find(child, id))
}

fn node(app: &mut Headless, id: &str) -> Value {
    let document = app.document();
    find(&document["root"], id)
        .unwrap_or_else(|| panic!("no #{id} in {document}"))
        .clone()
}

/// The texts under `node`, in order.
fn texts(node: &Value) -> String {
    let mut out = String::new();
    if let Some(text) = node["text"].as_str() {
        out.push_str(text);
    }
    for child in node["children"].as_array().into_iter().flatten() {
        out.push_str(&texts(child));
    }
    out
}

#[test]
fn a_text_changes() {
    let mut app = Headless::new(|| view! { <div id="t">"Hello"</div> }, None);
    assert_eq!(texts(&node(&mut app, "t")), "Hello");
    edit(
        &mut app,
        __hot!(plan { <div id="t">"Hello"</div> } { <div id="t">"Bye"</div> }),
    )
    .unwrap();
    assert_eq!(texts(&node(&mut app, "t")), "Bye");
}

/// `node` without its nodes' ids (another app numbers them otherwise).
fn look(node: &Value) -> Value {
    let mut node = node.clone();
    fn strip(value: &mut Value) {
        if let Some(map) = value.as_object_mut() {
            map.remove("id");
        }
        for child in value["children"].as_array_mut().into_iter().flatten() {
            strip(child);
        }
    }
    strip(&mut node);
    node
}

/// The node with `id` of `view` built as it is written, in an app of its own (one at a time on a
/// thread: the edited one is dropped first).
fn as_built<V: View + 'static>(view: impl FnOnce() -> V + 'static, id: &str) -> Value {
    look(&node(&mut Headless::new(view, None), id))
}

#[test]
fn a_class_changes() {
    let mut app = Headless::new(|| view! { <div id="c" class="p-4">"x"</div> }, None);
    let before = look(&node(&mut app, "c"));
    edit(
        &mut app,
        __hot!(plan { <div id="c" class="p-4">"x"</div> } { <div id="c" class="p-8">"x"</div> }),
    )
    .unwrap();
    let after = look(&node(&mut app, "c"));
    drop(app);
    assert_ne!(before, after);
    assert_eq!(
        after,
        as_built(|| view! { <div id="c" class="p-8">"x"</div> }, "c"),
        "as if built with it"
    );
}

/// Constants in other forms than plain (an alias's literal, `{"..."}`, a char for a string) are
/// built as their plain forms are, and change in place as they do.
#[test]
fn constants_in_any_form_change_in_place() {
    let mut app = Headless::new(
        || view! { <div id="c" style={{ color: "red", padding: 2 }} class={"p-4"} ariaLabel='a'>"x"</div> },
        None,
    );
    let before = look(&node(&mut app, "c"));
    edit(
        &mut app,
        __hot!(plan { <div id="c" style={{ color: "red", padding: 2 }} class={"p-4"} ariaLabel='a'>"x"</div> } { <div id="c" style={{ color: "blue", padding: 2 }} class={"p-8"} ariaLabel='b'>"x"</div> }),
    )
    .unwrap();
    let after = look(&node(&mut app, "c"));
    drop(app);
    assert_ne!(before, after);
    assert_eq!(
        after,
        as_built(
            || view! { <div id="c" style={{ color: "blue", padding: 2 }} class={"p-8"} ariaLabel='b'>"x"</div> },
            "c"
        ),
        "as if built with it"
    );
}

#[test]
fn a_style_changes() {
    let mut app = Headless::new(
        || view! { <div id="s" style="padding: 2px">"x"</div> },
        None,
    );
    edit(&mut app, __hot!(plan { <div id="s" style="padding: 2px">"x"</div> } { <div id="s" style="padding: 6px; opacity: 0.5">"x"</div> })).unwrap();
    let after = look(&node(&mut app, "s"));
    drop(app);
    assert_eq!(
        after,
        as_built(
            || view! { <div id="s" style="padding: 6px; opacity: 0.5">"x"</div> },
            "s"
        ),
        "as if built with it"
    );
}

#[test]
fn an_object_style_changes() {
    let mut app = Headless::new(
        || view! { <div id="s" style={{ padding: 2, opacity: 0.25 }}>"x"</div> },
        None,
    );
    edit(
        &mut app,
        __hot!(plan { <div id="s" style={{ padding: 2, opacity: 0.25 }}>"x"</div> } { <div id="s" style={{ padding: 8, opacity: 0.75 }}>"x"</div> }),
    )
    .unwrap();
    let after = look(&node(&mut app, "s"));
    drop(app);
    assert_eq!(
        after,
        as_built(
            || view! { <div id="s" style={{ padding: 8, opacity: 0.75 }}>"x"</div> },
            "s"
        ),
        "as if built with it"
    );
}

#[test]
fn a_literal_prop_of_a_component_changes() {
    let mut app = Headless::new(
        || view! { <Column id="col" gap={8}><Text id="t" size={18}>"a"</Text><Button id="b" variant="secondary">"go"</Button></Column> },
        None,
    );
    let before = look(&node(&mut app, "col"));
    edit(
        &mut app,
        __hot!(plan
            { <Column id="col" gap={8}><Text id="t" size={18}>"a"</Text><Button id="b" variant="secondary">"go"</Button></Column> }
            { <Column id="col" gap={20}><Text id="t" size={30}>"a"</Text><Button id="b" variant="destructive">"go"</Button></Column> }),
    )
    .unwrap();
    let after = look(&node(&mut app, "col"));
    drop(app);
    assert_ne!(before, after);
    let built = as_built(
        || view! { <Column id="col" gap={20}><Text id="t" size={30}>"a"</Text><Button id="b" variant="destructive">"go"</Button></Column> },
        "col",
    );
    assert_eq!(after, built, "as if built with the edit");
}

#[test]
fn a_literal_member_of_an_object_prop_of_a_built_in_falls_back_to_a_rebuild() {
    let mut app = Headless::new(
        || view! { <Select id="s" options={[{ value: "a", label: "First" }]} /> },
        None,
    );
    let reason = edit(
        &mut app,
        __hot!(plan { <Select id="s" options={[{ value: "a", label: "First" }]} /> } { <Select id="s" options={[{ value: "a", label: "Primeiro" }]} /> }),
    )
    .unwrap_err();
    assert!(
        reason.contains("`label` takes no reactive value"),
        "{reason}"
    );
}

#[derive(tarve_macros::Options, Clone)]
struct BadgeOptions {
    #[prop(default = Prop::Static(String::new()))]
    label: Prop<String>,
}

#[component]
fn Badged(badge: BadgeOptions, children: Children) -> impl View {
    let label = badge.label;
    let children = children.build();
    view! { <span id="badge">{move || label.get()}" "{children}</span> }
}

#[test]
fn a_literal_member_of_an_object_prop_and_a_text_child_of_an_app_component_change() {
    let mut app = Headless::new(
        || view! { <Badged badge={{ label: "First" }}>"one"</Badged> },
        None,
    );
    assert_eq!(texts(&node(&mut app, "badge")), "First one");
    edit(
        &mut app,
        __hot!(plan { <Badged badge={{ label: "First" }}>"one"</Badged> } { <Badged badge={{ label: "Primeiro" }}>"um"</Badged> }),
    )
    .unwrap();
    assert_eq!(texts(&node(&mut app, "badge")), "Primeiro um");
}

/// A component of the app whose prop is a plain `String`, not a `Prop`.
#[component]
fn Titled(title: String) -> impl View {
    view! { <span id="titled">{title}</span> }
}

#[test]
fn a_plain_setter_falls_back_to_a_rebuild() {
    let mut app = Headless::new(|| view! { <Titled title="Old"/> }, None);
    let reason = edit(
        &mut app,
        __hot!(plan { <Titled title="Old"/> } { <Titled title="New"/> }),
    )
    .unwrap_err();
    assert!(
        reason.contains("`title` takes no reactive value"),
        "{reason}"
    );
    assert_eq!(
        texts(&node(&mut app, "titled")),
        "Old",
        "the app stays as it was"
    );
}

#[test]
fn an_edited_closure_falls_back_to_a_rebuild() {
    let mut app = Headless::new(Counter, None);
    let reason = edit(
        &mut app,
        __hot!(plan
        {
            <div id="root">
                <span id="count">{move || count.get()}</span>
                <button id="inc" onClick={move |_| count.update(|v| *v += 1)}>"+"</button>
            </div>
        }
        {
            <div id="root">
                <span id="count">{move || count.get()}</span>
                <button id="inc" onClick={move |_| count.update(|v| *v += 2)}>"+"</button>
            </div>
        }),
    )
    .unwrap_err();
    assert!(reason.contains("attributes changed"), "{reason}");
}

/// Markup a prop builds in several places (Breadcrumb's `separator`, one per gap) takes an edit
/// in each.
#[test]
fn a_text_of_markup_built_in_every_gap_changes_in_every_gap() {
    let mut app = Headless::new(
        || view! { <Breadcrumb id="trail" items={[{ label: "A" }, { label: "B" }, { label: "C" }]} separator={<Text>"›"</Text>} /> },
        None,
    );
    assert_eq!(texts(&node(&mut app, "trail")), "A›B›C");
    edit(
        &mut app,
        __hot!(plan
            { <Breadcrumb id="trail" items={[{ label: "A" }, { label: "B" }, { label: "C" }]} separator={<Text>"›"</Text>} /> }
            { <Breadcrumb id="trail" items={[{ label: "A" }, { label: "B" }, { label: "C" }]} separator={<Text>"»"</Text>} /> }),
    )
    .unwrap();
    assert_eq!(texts(&node(&mut app, "trail")), "A»B»C");
}

#[test]
fn a_literal_of_another_type_falls_back_to_a_rebuild() {
    let reason = edit(
        &mut Headless::new(|| view! { <Text id="t" size={18}>"a"</Text> }, None),
        __hot!(plan { <Text id="t" size={18}>"a"</Text> } { <Text id="t" size={18.5}>"a"</Text> }),
    )
    .unwrap_err();
    assert!(reason.contains("changed type"), "{reason}");
}

fn Counter() -> impl View {
    let count = signal(0);
    view! {
        <div id="root">
            <span id="count">{move || count.get()}</span>
            <button id="inc" onClick={move |_| count.update(|v| *v += 1)}>"+"</button>
        </div>
    }
}

#[test]
fn elements_added_moved_and_removed_around_a_counter_keep_its_value() {
    let mut app = Headless::new(Counter, None);
    let press = |app: &mut Headless| {
        let document = app.document();
        let root = find(&document["root"], "root").expect("#root").clone();
        let at = root["children"]
            .as_array()
            .unwrap()
            .iter()
            .position(|c| c["id"] == "inc")
            .expect("#inc");
        let path = position(&document["root"], "root").expect("#root's place");
        app.fire(&[path, vec![at]].concat(), "onClick", &[])
            .unwrap();
    };
    press(&mut app);
    press(&mut app);
    assert_eq!(texts(&node(&mut app, "count")), "2");
    let built = __hot!(plan
    {
        <div id="root">
            <span id="count">{move || count.get()}</span>
            <button id="inc" onClick={move |_| count.update(|v| *v += 1)}>"+"</button>
        </div>
    }
    {
        <div id="root">
            <button id="inc" onClick={move |_| count.update(|v| *v += 1)}>"+"</button>
            <p style="padding: 4px">"Count:"</p>
            <span id="count">{move || count.get()}</span>
        </div>
    });
    edit(&mut app, built).unwrap();
    let root = node(&mut app, "root");
    assert_eq!(texts(&root), "+Count:2", "moved, added, the count kept");
    press(&mut app);
    assert_eq!(
        texts(&node(&mut app, "count")),
        "3",
        "the handler still counts"
    );
    let removed = __hot!(plan
    {
        <div id="root">
            <span id="count">{move || count.get()}</span>
            <button id="inc" onClick={move |_| count.update(|v| *v += 1)}>"+"</button>
        </div>
    }
    {
        <div id="root">
            <span id="count">{move || count.get()}</span>
        </div>
    });
    edit(&mut app, removed).unwrap();
    assert_eq!(
        texts(&node(&mut app, "root")),
        "3",
        "the button and the new text gone, the count kept"
    );
}

/// Child indices from `node` to the node with `id`.
fn position(node: &Value, id: &str) -> Option<Vec<usize>> {
    if node["id"] == id {
        return Some(Vec::new());
    }
    node["children"]
        .as_array()?
        .iter()
        .enumerate()
        .find_map(|(k, child)| {
            let mut path = position(child, id)?;
            path.insert(0, k);
            Some(path)
        })
}

fn List(items: Signal<Vec<u32>>) -> impl View {
    view! {
        <div id="list">
            <For each={items} key={|i: &u32| *i}>{|i: u32| <span class="row">"item "{i}</span>}</For>
        </div>
    }
}

#[test]
fn a_list_rows_view_changes_in_every_row() {
    let items = signal(vec![1, 2]);
    let mut app = Headless::new(move || List(items), None);
    assert_eq!(texts(&node(&mut app, "list")), "item 1item 2");
    edit(
        &mut app,
        __hot!(plan
            {
                <div id="list">
                    <For each={items} key={|i: &u32| *i}>{|i: u32| <span class="row">"item "{i}</span>}</For>
                </div>
            }
            {
                <div id="list">
                    <For each={items} key={|i: &u32| *i}>{|i: u32| <span class="row">"row "{i}<b>"!"</b></span>}</For>
                </div>
            }),
    )
    .unwrap();
    assert_eq!(texts(&node(&mut app, "list")), "row 1!row 2!");
    items.set(vec![1, 2, 3]);
    app.advance(Duration::ZERO);
    assert_eq!(
        texts(&node(&mut app, "list")),
        "row 1!row 2!row 3!",
        "a row built after the edit has it too"
    );
}

/// Where each `view!` starts on the line of this file holding `marker`, as `tarve dev` counts:
/// lines and columns from 1, columns in characters.
fn calls_on_line_of(marker: &str) -> Vec<(u32, u32)> {
    let source = include_str!("hot.rs");
    let (index, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(marker) && !line.contains("calls_on_line_of"))
        .expect("the marker's line");
    line.match_indices("view!")
        .map(|(byte, _)| (index as u32 + 1, line[..byte].chars().count() as u32 + 1))
        .collect()
}

#[test]
fn a_view_inside_another_is_named_by_its_own_call_and_takes_its_own_edits() {
    let mut app = Headless::new(
        || view! { <div id="nested-outer">{ view! { <span id="inner">"inner"</span> } }</div> },
        None,
    );
    let calls = calls_on_line_of("id=\"nested-outer\"");
    let named: Vec<(u32, u32)> = hot::views()
        .into_iter()
        .map(|(_, line, column)| (line, column))
        .collect();
    assert_eq!(named, calls);
    let (file, ..) = hot::first_view().expect("a view ran");
    let (line, column) = calls[1];
    hot::apply(
        file,
        line,
        column,
        __hot!(plan { <span id="inner">"inner"</span> } { <span id="inner">"edited"</span> }),
    )
    .unwrap();
    app.advance(Duration::ZERO);
    assert_eq!(texts(&node(&mut app, "nested-outer")), "edited");
}

/// Rust expressions holding markup, moved: each takes its own markup's edit, as the source has it,
/// never the markup that was in its place before.
#[test]
fn markup_inside_swapped_expressions_stays_with_them() {
    let (a, c) = (true, true);
    let mut app = Headless::new(
        move || view! { <div id="sw">{a.then(|| <b>"x"</b>)}{c.then(|| <b>"y"</b>)}</div> },
        None,
    );
    assert_eq!(texts(&node(&mut app, "sw")), "xy");
    edit(
        &mut app,
        __hot!(plan
            { <div id="sw">{a.then(|| <b>"x"</b>)}{c.then(|| <b>"y"</b>)}</div> }
            { <div id="sw">{c.then(|| <b>"Y"</b>)}{a.then(|| <b>"x"</b>)}</div> }),
    )
    .unwrap();
    assert_eq!(texts(&node(&mut app, "sw")), "Yx");
}

/// Markup in a prop and in a child expression, swapped: each stays its holder's.
#[test]
fn markup_of_a_prop_and_of_an_expression_swapped_stay_their_holders() {
    let a = true;
    let mut app = Headless::new(
        move || view! { <div id="mix">{a.then(|| <i>"x"</i>)}<Breadcrumb items={[{ label: "A" }, { label: "B" }]} separator={<b>"/"</b>}/></div> },
        None,
    );
    assert_eq!(texts(&node(&mut app, "mix")), "xA/B");
    edit(
        &mut app,
        __hot!(plan
            { <div id="mix">{a.then(|| <i>"x"</i>)}<Breadcrumb items={[{ label: "A" }, { label: "B" }]} separator={<b>"/"</b>}/></div> }
            { <div id="mix"><Breadcrumb items={[{ label: "A" }, { label: "B" }]} separator={<b>"|"</b>}/>{a.then(|| <i>"z"</i>)}</div> }),
    )
    .unwrap();
    let after = look(&node(&mut app, "mix"));
    drop(app);
    assert_eq!(texts(&after), "A|Bz");
    assert_eq!(
        after,
        as_built(
            move || view! { <div id="mix"><Breadcrumb items={[{ label: "A" }, { label: "B" }]} separator={<b>"|"</b>}/>{a.then(|| <i>"z"</i>)}</div> },
            "mix"
        ),
        "as if built with it"
    );
}

/// A conditional's arms moved past another expression, and an expression wrapped in a new
/// element: each arm and expression keeps its markup.
#[test]
fn arms_moved_and_an_expression_wrapped_keep_their_markup() {
    let (n, c) = (true, false);
    let mut app = Headless::new(
        move || view! { <div id="mv">{n.then(|| <u>"n"</u>)}{c ? <b>"x"</b> : <i>"y"</i>}</div> },
        None,
    );
    assert_eq!(texts(&node(&mut app, "mv")), "ny");
    edit(
        &mut app,
        __hot!(plan
            { <div id="mv">{n.then(|| <u>"n"</u>)}{c ? <b>"x"</b> : <i>"y"</i>}</div> }
            { <div id="mv">{c ? <b>"X"</b> : <i>"Y"</i>}<p>{n.then(|| <u>"N"</u>)}</p></div> }),
    )
    .unwrap();
    let after = look(&node(&mut app, "mv"));
    drop(app);
    assert_eq!(texts(&after), "YN");
    assert_eq!(
        after,
        as_built(
            move || view! { <div id="mv">{c ? <b>"X"</b> : <i>"Y"</i>}<p>{n.then(|| <u>"N"</u>)}</p></div> },
            "mv"
        ),
        "as if built with it"
    );
}

/// Markup that a duplicated or removed expression holds asks for a rebuild: the running views
/// have no template for it, or one too many.
#[test]
fn markup_of_a_duplicated_or_removed_expression_asks_for_a_rebuild() {
    for plan in [
        __hot!(plan { <div>{a.then(|| <b>"x"</b>)}</div> } { <div>{a.then(|| <b>"x"</b>)}{a.then(|| <b>"x"</b>)}</div> }),
        __hot!(plan { <div>{a.then(|| <b>"x"</b>)}{c.then(|| <b>"y"</b>)}</div> } { <div>{c.then(|| <b>"y"</b>)}</div> }),
        __hot!(plan { <div>{a.then(|| <b>"x"</b>)}</div> } { <div>{a.then(|| <b>"x"</b>)}<Breadcrumb separator={<b>"/"</b>}/></div> }),
    ] {
        assert!(plan.starts_with("{\"rebuild\":"), "{plan}");
    }
}

/// The arms of a conditional, an element and a fragment (one type in Rust as in TSX), each take an
/// edit, the arm not shown once it shows.
#[test]
fn a_text_in_either_arm_of_a_conditional_changes() {
    let wide = signal(false);
    let mut app = Headless::new(
        move || view! { <div id="arms">{move || wide.get() ? <><Text>"a"</Text><Text>"b"</Text></> : <Text>"c"</Text>}</div> },
        None,
    );
    assert_eq!(texts(&node(&mut app, "arms")), "c");
    edit(
        &mut app,
        __hot!(plan
            { <div id="arms">{move || wide.get() ? <><Text>"a"</Text><Text>"b"</Text></> : <Text>"c"</Text>}</div> }
            { <div id="arms">{move || wide.get() ? <><Text>"A"</Text><Text>"b"</Text></> : <Text>"C"</Text>}</div> }),
    )
    .unwrap();
    assert_eq!(texts(&node(&mut app, "arms")), "C");
    wide.set(true);
    app.advance(Duration::ZERO);
    assert_eq!(texts(&node(&mut app, "arms")), "Ab");
}
