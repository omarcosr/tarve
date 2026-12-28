//! Compile errors for list items lacking a derive, a literal of another type than its prop's,
//! children given where they would be built more than once and a prop named `key`, and `key`,
//! `ref` and spreads compiling on every tag that takes them: each case compiles a snippet with
//! rustc against the `tarve` built for this test, then checks every error's message and the source
//! text it points at. `cargo test -p tarve --test item_derives`.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[path = "support/cargo.rs"]
mod cargo;
#[path = "support/rustc.rs"]
mod rustc;

const PRELUDE: &str = "#![allow(dead_code, unused, non_snake_case)]\nuse tarve::prelude::*;\n";

/// Where the cases are written and compiled.
fn case_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("item_derives")
}

/// The `libtarve` rlib this test links and rustc's `@file` finding the crates of its build, as
/// cargo names them (building this test again as cargo test does, with its profile, target dir and
/// features: nothing to build when they are fresh).
fn tarve_lib() -> &'static (PathBuf, String) {
    static LIB: OnceLock<(PathBuf, String)> = OnceLock::new();
    LIB.get_or_init(|| {
        let mut cargo = cargo::as_built(&[
            "test",
            "--no-run",
            "--message-format=json",
            "-p",
            "tarve",
            "--test",
            env!("CARGO_CRATE_NAME"),
        ]);
        let features: Vec<&str> = [
            ("testing", cfg!(feature = "testing")),
            ("updates", cfg!(feature = "updates")),
            ("hot", cfg!(feature = "hot")),
        ]
        .into_iter()
        .filter_map(|(name, on)| on.then_some(name))
        .collect();
        if !features.is_empty() {
            cargo.args(["--features", &features.join(",")]);
        }
        let out = cargo.output().expect("run cargo");
        assert!(
            out.status.success(),
            "cargo test --no-run failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let artifacts: Vec<Value> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|json| json["reason"] == "compiler-artifact")
            .collect();
        let files = |json: &Value| {
            json["filenames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|file| file.as_str().map(PathBuf::from))
                .collect::<Vec<_>>()
        };
        let lib = artifacts
            .iter()
            .filter(|json| json["target"]["name"] == "tarve")
            .flat_map(files)
            .find(|file| file.extension().is_some_and(|ext| ext == "rlib"))
            .expect("cargo named the tarve rlib");
        std::fs::create_dir_all(case_dir()).expect("the case dir");
        (
            lib,
            rustc::dependency_args(&case_dir(), artifacts.iter().flat_map(files)),
        )
    })
}

/// Compiles `body` after the prelude; gives each error's message and the source text under its
/// primary span (the markup in the case that led there, for a span inside a macro), and rustc's
/// rendered output.
fn compile(name: &str, body: &str) -> (Vec<(String, String)>, String) {
    let source = format!("{PRELUDE}{body}");
    let (lib, dependencies) = tarve_lib();
    let dir = case_dir();
    let file = dir.join(format!("{name}.rs"));
    std::fs::write(&file, &source).expect("write the case");
    let output = Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()))
        .args([
            "--edition=2024",
            "--error-format=json",
            "--crate-type=lib",
            "--emit=metadata",
        ])
        .arg(format!("--crate-name={name}"))
        .arg("--extern")
        .arg(format!("tarve={}", lib.display()))
        .arg(dependencies)
        .arg("--out-dir")
        .arg(&dir)
        .arg(&file)
        .output()
        .expect("run rustc");
    let lines: Vec<&str> = source.lines().collect();
    let in_case = |span: &Value| {
        span["file_name"]
            .as_str()
            .is_some_and(|f| Path::new(f).ends_with(file.file_name().unwrap_or_default()))
    };
    let mut errors = Vec::new();
    let mut rendered = String::new();
    for json in String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        if json["level"] != "error" {
            continue;
        }
        let message = json["message"].as_str().unwrap_or_default().to_string();
        if message.starts_with("aborting due to") {
            continue;
        }
        rendered.push_str(json["rendered"].as_str().unwrap_or_default());
        let spans = json["spans"].as_array().cloned().unwrap_or_default();
        let Some(mut span) = spans.iter().find(|span| span["is_primary"] == true) else {
            errors.push((message, String::new()));
            continue;
        };
        while !in_case(span) && !span["expansion"]["span"].is_null() {
            span = &span["expansion"]["span"];
        }
        if !in_case(span) {
            errors.push((
                message,
                format!("<outside the case: {}>", span["file_name"]),
            ));
            continue;
        }
        let num = |key: &str| span[key].as_u64().unwrap_or_default() as usize;
        let (l0, l1, c0, c1) = (
            num("line_start"),
            num("line_end"),
            num("column_start"),
            num("column_end"),
        );
        let mut snippet = String::new();
        for l in l0..=l1 {
            let text: Vec<char> = lines
                .get(l - 1)
                .copied()
                .unwrap_or_default()
                .chars()
                .collect();
            let from = if l == l0 { c0 - 1 } else { 0 };
            let to = if l == l1 { c1 - 1 } else { text.len() };
            if l > l0 {
                snippet.push('\n');
            }
            snippet.extend(&text[from.min(text.len())..to.min(text.len())]);
        }
        errors.push((message, snippet));
    }
    (errors, rendered)
}

/// Compiles case `name`: every error is one of `wanted` (message start), at the markup, and each of
/// `wanted` is there (how many times rustc gives one is not checked).
#[track_caller]
fn expect(name: &str, wanted: &[&str]) {
    let body = CASES
        .iter()
        .find(|(case, _)| *case == name)
        .expect("no such case")
        .1;
    let (errors, rendered) = compile(name, body);
    let known = errors.iter().all(|(message, snippet)| {
        wanted.iter().any(|w| message.starts_with(w))
            && !snippet.is_empty()
            && !snippet.starts_with("<outside")
    });
    let all = wanted
        .iter()
        .all(|w| errors.iter().any(|(message, _)| message.starts_with(w)));
    assert!(
        known && all,
        "{name}: expected {wanted:#?}\nfound {errors:#?}\n\nrustc output:\n{rendered}"
    );
}

const FOR_CLONE: &str = "the items of a <For> are cloned: derive Clone for `P`";
const FOR_EQ: &str = "the items of a <For> are compared: derive PartialEq for `P`";
const LIST_CLONE: &str = "the items of a List, VirtualList or Overflow and the rows of a Table or DataTable are cloned: derive Clone for `P`";
const LIST_EQ: &str = "the items of a List, VirtualList or Overflow and the rows of a Table or DataTable are compared: derive PartialEq for `P`";
const TREE_CLONE: &str =
    "the `data` of a TreeView's nodes is cloned with its node: derive Clone for `P`";
/// `impl Record for P {}` without Clone, `Record`'s supertrait: rustc's own error at that impl.
const RECORD_CLONE: &str = "the trait bound `P: Clone` is not satisfied";

#[test]
fn for_items() {
    expect("for_none", &[FOR_CLONE, FOR_EQ]);
    expect("for_clone", &[FOR_EQ]);
    expect("for_eq", &[FOR_CLONE]);
    expect("for_ok", &[]);
}

#[test]
fn list_items() {
    expect("list_none", &[LIST_CLONE, LIST_EQ]);
    expect("list_clone", &[LIST_EQ]);
    expect("list_eq", &[LIST_CLONE]);
    expect("list_untyped_none", &[LIST_CLONE, LIST_EQ]);
    expect("list_ok", &[]);
}

#[test]
fn virtual_list_and_overflow_items() {
    expect("virtual_none", &[LIST_CLONE, LIST_EQ]);
    expect("virtual_clone", &[LIST_EQ]);
    expect("virtual_eq", &[LIST_CLONE]);
    expect("overflow_none", &[LIST_CLONE, LIST_EQ]);
    expect("overflow_clone", &[LIST_EQ]);
}

#[test]
fn table_and_grid_rows() {
    expect("table_clone", &[LIST_EQ]);
    expect("data_table_clone", &[LIST_EQ]);
    expect("table_none", &[RECORD_CLONE, LIST_EQ]);
    expect("grid_none", &[RECORD_CLONE]);
    expect("table_ok", &[]);
}

#[test]
fn tree_view_data() {
    expect("tree_none", &[TREE_CLONE]);
    expect("tree_ok", &[]);
}

/// A string literal where a prop takes a bool or a number names the prop's type and the literal's.
#[test]
fn literals_of_another_type() {
    expect(
        "literal_types",
        &[
            "a `Prop<bool>` prop takes no `&str`",
            "a `Prop<f64>` prop takes no `&str`",
        ],
    );
}

/// `{children}` builds them once: wherever markup places them it compiles, and a prop that builds
/// its children each time it shows them (`Show`'s) takes a `ChildrenFn`.
#[test]
fn children_where_markup_places_them() {
    expect("children_placed", &[]);
    expect(
        "children_shown_again",
        &["cannot move out of value, a captured variable in an `Fn` closure"],
    );
}

/// `key` on every tag TSX takes one on: an app's components with and without props, a
/// `#[derive(Props)]` one, a generic one, tarve's own, `Fragment` and elements, in lists, `<For>`
/// rows, conditionals and regions, beside children, `ref` and a spread, and with no prelude in scope.
#[test]
fn keys_on_every_tag() {
    expect("keyed_tags", &[]);
    expect("keyed_without_prelude", &[]);
    expect("refs_and_spread", &[]);
}

/// A prop named `key` is refused where it is declared: markup's `key` is the tag's identity.
#[test]
fn a_prop_named_key() {
    expect("key_prop", &["a prop can't be named `key`"]);
}

/// Every case at once, printed (`-- --nocapture --ignored dump`): what the errors are now.
#[test]
#[ignore = "prints the errors of every case"]
fn dump() {
    for (name, body) in CASES {
        let (errors, rendered) = compile(name, body);
        println!(
            "=== {name}: {} error(s)\n{errors:#?}\n{rendered}",
            errors.len()
        );
    }
}

macro_rules! cases {
    ($($name:ident: $item:literal, $use:literal;)*) => {
        const CASES: &[(&str, &str)] = &[$((stringify!($name), concat!($item, $use)),)*];
    };
}

cases! {
    for_none: "struct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <For each={items} key={|p: &P| p.id}>{|p: P| view! { <Text>{p.name}</Text> }}</For> } }\n";
    for_clone: "#[derive(Clone)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <For each={items} key={|p: &P| p.id}>{|p: P| view! { <Text>{p.name}</Text> }}</For> } }\n";
    for_eq: "#[derive(PartialEq)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <For each={items} key={|p: &P| p.id}>{|p: P| view! { <Text>{p.name}</Text> }}</For> } }\n";
    for_ok: "#[derive(Clone, PartialEq)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <For each={items} key={|p: &P| p.id}>{|p: P| view! { <Text>{p.name}</Text> }}</For> } }\n";
    list_none: "struct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <List<P> items={items} keyForItem={|p: &P, _| p.id as f64} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    list_clone: "#[derive(Clone)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <List<P> items={items} keyForItem={|p: &P, _| p.id as f64} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    list_eq: "#[derive(PartialEq)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <List<P> items={items} keyForItem={|p: &P, _| p.id as f64} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    list_untyped_none: "struct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <List items={items} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    list_ok: "#[derive(Clone, PartialEq)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <List items={items} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    virtual_none: "struct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <VirtualList<P> items={items} itemHeight={20} height={200} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    virtual_clone: "#[derive(Clone)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <VirtualList<P> items={items} itemHeight={20} height={200} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    virtual_eq: "#[derive(PartialEq)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <VirtualList<P> items={items} itemHeight={20} height={200} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    overflow_none: "struct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <Overflow<P> items={items} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    overflow_clone: "#[derive(Clone)]\nstruct P { id: i64, name: String }\n", "fn f(items: Vec<P>) -> Node { view! { <Overflow<P> items={items} renderItem={|p: P| view! { <Text>{p.name}</Text> }} /> } }\n";
    table_clone: "#[derive(Clone)]\nstruct P { id: i64, name: String }\nimpl tarve::components::Record for P {}\n", "fn f(data: Vec<P>) -> Node { view! { <Table<P> data={data} columns={vec![tarve::components::TableColumn::new(\"name\", \"Name\")]} /> } }\n";
    data_table_clone: "#[derive(Clone)]\nstruct P { id: i64, name: String }\nimpl tarve::components::Record for P {}\n", "fn f(data: Vec<P>) -> Node { view! { <DataTable<P> data={data} columns={vec![tarve::components::TableColumn::new(\"name\", \"Name\")]} /> } }\n";
    table_none: "struct P { id: i64, name: String }\nimpl tarve::components::Record for P {}\n", "fn f(data: Vec<P>) -> Node { view! { <Table<P> data={data} columns={vec![tarve::components::TableColumn::new(\"name\", \"Name\")]} /> } }\n";
    table_ok: "#[derive(Clone, PartialEq)]\nstruct P { id: i64, name: String }\nimpl tarve::components::Record for P {}\n", "fn f(data: Vec<P>) -> Node { view! { <Table<P> data={data} columns={vec![tarve::components::TableColumn::new(\"name\", \"Name\")]} /> } }\n";
    grid_none: "struct P { id: i64, name: String }\nimpl tarve::components::Record for P {}\n", "fn f(rows: Vec<P>) -> Node { view! { <DataGrid<P> rows={rows} rowKey={|row: &P, _| row.id as f64} columns={vec![tarve::components::DataGridColumn::<P>::new(\"name\", \"Name\")]} /> } }\n";
    tree_none: "struct P { id: i64, name: String }\n", "fn f(data: P) -> Node { view! { <TreeView<P> nodes={vec![tarve::components::TreeNode::new(\"a\", \"A\").data(data)]} /> } }\n";
    tree_ok: "#[derive(Clone)]\nstruct P { id: i64, name: String }\n", "fn f(data: P) -> Node { view! { <TreeView<P> nodes={vec![tarve::components::TreeNode::new(\"a\", \"A\").data(data)]} /> } }\n";
    literal_types: "", "fn f() -> Node { view! { <div><input disabled=\"yes\" /><Text weight=\"bold\">\"x\"</Text></div> } }\n";
    children_placed: "#[component]\nfn Panel(children: Children) -> impl View { view! { <Column>{children}</Column> } }\n", "#[component]\nfn Placed(on: bool, n: u8, children: Children) -> impl View {\n    match n {\n        0 => view! { <Column><Text>\"a\"</Text>{children}<Text>\"b\"</Text></Column> },\n        1 => view! { {children} },\n        2 => view! { <Column>{on && children}</Column> },\n        3 => view! { <Column>{on ? children : <Text>\"off\"</Text>}</Column> },\n        4 => view! { <Column>{if on { Some(children) } else { None }}</Column> },\n        5 => view! { <Card title=\"T\"><Panel>{children}</Panel></Card> },\n        6 => view! { <Column><>{children}</></Column> },\n        _ => view! { <Column><Fragment key={n}>{children}</Fragment></Column> },\n    }\n}\n";
    children_shown_again: "", "#[component]\nfn Panel(on: bool, children: Children) -> impl View { view! { <Show when={on}>{children}</Show> } }\n";
    keyed_tags: "#[component]\nfn Line(item: i32, label: String) -> impl View { view! { <Text>{label}{item}</Text> } }\n#[derive(Props)]\nstruct TileProps { title: String, #[prop(optional)] count: u8 }\nfn Tile(TileProps { title, count }: TileProps) -> impl View { view! { <Text>{title}{count}</Text> } }\n#[component]\nfn Pick<T: Clone + 'static>(items: Vec<T>) -> impl View { view! { <Text>{items.len()}</Text> } }\n#[component]\nfn Panel(title: String, children: Children) -> impl View { view! { <Column><Text>{title}</Text>{children}</Column> } }\n#[component]\nfn Bare() -> impl View { view! { <Text>\"bare\"</Text> } }\n#[derive(Clone, PartialEq)]\nstruct Item { id: u32, label: String }\n", "fn f(items: Signal<Vec<Item>>, on: Signal<bool>) -> Node { view! { <Column>\n    {move || items.get().into_iter().map(|item| <Line key={item.id} item={1} label={item.label} />).collect::<Vec<_>>()}\n    <For each={move || items.get()} key={|item: &Item| item.id}>{|item: Item| view! { <Tile key={item.id} title={item.label} /> }}</For>\n    {move || on.get() && <Pick<u8> key=\"p\" items={vec![1u8]} />}\n    {move || if on.get() { view! { <Panel key={1} title=\"a\"><Text>\"x\"</Text></Panel> } } else { view! { <Bare key={2} /> } }}\n    {on.get() ? <Line key={10} item={2} label=\"t\" /> : <Tile key={11} title=\"e\" />}\n    <Card key={3} title=\"c\"><Text>\"c\"</Text></Card>\n    <Text key={4}>\"t\"</Text>\n    <ErrorBoundary key={5} fallback={move |_, _| <Text>\"failed\"</Text>}><Text>\"ok\"</Text></ErrorBoundary>\n    <AnimatePresence key={6} present exit={{ opacity: 0 }}><View /></AnimatePresence>\n    <Fragment key={7}><Text>\"f\"</Text></Fragment>\n    <div key={8} />\n</Column> } }\n";
    keyed_without_prelude: "", "mod inner {\n    use tarve::{Node, View, component, view};\n    #[component]\n    fn Chip(label: String) -> impl View { view! { <tarve::components::Text>{label}</tarve::components::Text> } }\n    pub fn f() -> Node { view! { <tarve::components::Column><Chip key={1} label=\"a\" /><Chip key={2} label=\"b\" /></tarve::components::Column> } }\n}\n";
    refs_and_spread: "struct Handle { n: u8 }\n#[component]\nfn Field(r#ref: Option<Ref<Handle>>, label: String) -> impl View { expose(r#ref, Handle { n: 1 }); view! { <Text>{label}</Text> } }\n#[component]\nfn Forward(r#ref: Option<NodeRef>, label: String) -> impl View { view! { <input ref={r#ref} value={label} /> } }\n#[component]\nfn Line(item: i32, label: String, children: Option<Children>) -> impl View { view! { <Row><Text>{label}{item}</Text>{children}</Row> } }\n", "fn f(handle: Ref<Handle>, node: NodeRef, props: LineProps) -> Node { view! { <Column>\n    <Field ref={handle} label=\"a\" />\n    <Field key={1} ref={handle} label=\"b\" />\n    <Forward key={2} ref={node} label=\"c\" />\n    <Line {...props} />\n    <Line key={3} {...LineProps { item: 1, label: String::from(\"x\"), children: None }} />\n    <Line key={4} item={1} label=\"y\"><Text>\"kid\"</Text></Line>\n</Column> } }\n";
    key_prop: "#[component]\nfn Tag(key: String, label: String) -> impl View { view! { <Text>{label}</Text> } }\n#[derive(Props)]\nstruct ChipProps { key: u32 }\n", "";
}
