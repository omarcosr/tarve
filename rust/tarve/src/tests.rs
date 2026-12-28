//! Apps rendered headless: what the first frame holds, and the exact commands each change sends.
#![allow(non_snake_case)]

use crate::IntoProp;
use crate::StyleKey;
use crate::dom;
use crate::prelude::*;
use crate::reactive::live_nodes;
use crate::testing::Headless;
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use tarve_native::host::{Click, Event, TextValue};
use tarve_native::host::{Command, Node as NativeNode, NodeSet, TreeMutation};

mod image_codecs;
mod keyed_components;
mod keyed_rows;
mod refused;
mod takeover;
mod typed_ahead;

/// Native takes values and hears none of the app's JSON (its host types hold none: native's
/// `no_type_of_the_host_api_holds_json`), and no app code turns JSON into such a value or a value
/// into JSON on the way: only test documents (`testing.rs`) write native's values as JSON.
#[test]
fn no_app_code_converts_values_through_json() {
    fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "tests" {
                    walk(&path, found);
                }
                continue;
            }
            if !name.ends_with(".rs") || name.ends_with("tests.rs") || name == "testing.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\r\n", "\n");
            let code = text
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or_default();
            for (number, line) in code.lines().enumerate() {
                let line = line.split("//").next().unwrap_or_default();
                if line.contains("serde_json::from_value") || line.contains("serde_json::to_value")
                {
                    found.push(format!("{}:{}", path.display(), number + 1));
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(
        found.is_empty(),
        "values converted through JSON:\n{}",
        found.join("\n")
    );
}

fn Counter() -> impl View {
    let count = signal(0);
    view! {
        <div style="padding: 20px">
            <Text>{move || count.get()}</Text>
            <Button onClick={move |_| count.update(|v| *v += 1)}>"Incrementar"</Button>
        </div>
    }
}

/// A signal made inside the view, handed to the test.
fn slot<T: 'static>() -> Rc<Cell<Option<Signal<T>>>> {
    Rc::new(Cell::new(None))
}

fn compiled() -> usize {
    dom::with(|dom| std::mem::take(&mut dom.compiled))
}

fn sets(commands: Vec<Command>) -> Vec<NodeSet> {
    match <[Command; 1]>::try_from(commands) {
        Ok([Command::SetNodes { nodes }]) => nodes,
        Ok([other]) => panic!("expected one node set command, got {other:?}"),
        Err(commands) => panic!("expected one command, got {commands:?}"),
    }
}

fn mutations(commands: Vec<Command>) -> Vec<TreeMutation> {
    match <[Command; 1]>::try_from(commands) {
        Ok([Command::Mutate { mutations }]) => mutations,
        Ok([other]) => panic!("expected one mutation batch, got {other:?}"),
        Err(commands) => panic!("expected one command, got {commands:?}"),
    }
}

fn style(node: &NativeNode, key: &str) -> Value {
    node.style
        .to_json()
        .get(key)
        .cloned()
        .unwrap_or(Value::Null)
}

#[test]
fn the_counter_renders_its_first_frame() {
    let mut app = Headless::new(Counter, None);
    let window_id = app.id_at(&[]).unwrap();
    let window = app.node(&window_id).unwrap();
    assert_eq!(window.kind_name(), "window");
    assert_eq!(style(&window, "background"), json!("#fafafa"));
    let [div] = &window.children[..] else {
        panic!("one child: {window:?}")
    };
    assert_eq!(div.kind_name(), "view");
    assert_eq!(style(div, "padding"), json!(20));
    let [text, button] = &div.children[..] else {
        panic!("two children: {div:?}")
    };
    assert_eq!((text.kind_name(), text.text.as_str()), ("text", "0"));
    assert_eq!(style(text, "fontSize"), json!(14));
    assert_eq!(style(text, "foreground"), json!("#18181b"));
    assert_eq!(
        (button.kind_name(), button.text.as_str()),
        ("button", "Incrementar")
    );
    assert_eq!(style(button, "background"), json!("#18181b"));
    assert_eq!(style(button, "height"), json!(36));
    assert_eq!(style(button, "hover"), json!({ "background": "#303036" }));
    assert!(
        style(button, "focusVisible").is_object(),
        "a control gets the focus ring"
    );
    let document = app.document();
    assert_eq!(document["window"]["title"], json!("Tarve"));
    assert_eq!(document["window"]["width"], json!(1120));
    assert_eq!(
        document["root"]["children"][0]["children"][0]["text"],
        json!("0")
    );
}

#[test]
fn a_click_sets_one_text_and_compiles_one_node() {
    let mut app = Headless::new(Counter, None);
    let text = app.id_at(&[0, 0]).unwrap();
    compiled();
    app.fire(&[0, 1], "onClick", &[]).unwrap();
    let sets = sets(app.commands());
    assert_eq!(compiled(), 1, "only the text compiled again");
    let [set] = &sets[..] else {
        panic!("one node set: {sets:?}")
    };
    assert_eq!(&*set.id, text.as_str());
    assert_eq!(set.text.as_deref(), Some("1"));
    assert!(set.style.is_none());
    app.fire(&[0, 1], "onClick", &[]).unwrap();
    assert_eq!(app.node(&text).unwrap().text, "2");
}

#[test]
fn handlers_of_one_wake_send_one_command() {
    let mut app = Headless::new(Counter, None);
    let button = app.id_at(&[0, 1]).unwrap();
    let click = || Event::Click(Click::of(button.clone()));
    app.send_many([click(), click(), click()]);
    let sets = sets(app.commands());
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].text.as_deref(), Some("3"));
}

#[test]
fn a_held_input_that_changes_nothing_is_answered() {
    let mut app = Headless::new(
        || view! { <Button onClick={|_| {}}>"Nothing"</Button> },
        None,
    );
    let button = app.id_at(&[0]).unwrap();
    app.send(Event::Click(Click::of(button)), true);
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::Patch { nodes }] if nodes.is_empty()),
        "{commands:?}"
    );
}

#[test]
fn a_reactive_style_value_sets_one_key() {
    let color = slot::<&'static str>();
    let handle = color.clone();
    let mut app = Headless::new(
        move || {
            let color = signal("red");
            handle.set(Some(color));
            view! { <div style={{ background: move || color.get(), padding: 4 }}>"box"</div> }
        },
        None,
    );
    let div = app.id_at(&[0]).unwrap();
    assert_eq!(
        style(&app.node(&div).unwrap(), "background"),
        json!("#ff0000")
    );
    color.get().unwrap().set("blue");
    app.advance(Duration::ZERO);
    let sets = sets(app.commands());
    let [set] = &sets[..] else {
        panic!("one node set: {sets:?}")
    };
    assert_eq!(&*set.id, div.as_str());
    let style: Vec<_> = set
        .style
        .as_ref()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.name().to_string(), value.to_json(key)))
        .collect();
    assert_eq!(style, [("background".to_string(), json!("#0000ff"))]);
    assert!(set.text.is_none());
}

/// A key a reactive `None` unsets leaves the style noted as reading `currentcolor` while a colour
/// it keeps does: native resolves the mix instead of painting it black.
#[test]
fn a_style_with_an_unset_key_still_reads_current_color() {
    let mut app = Headless::new(
        || view! { <div style={{ background: "color-mix(in srgb, currentcolor 50%, red)", width: move || None::<f64> }}>"box"</div> },
        None,
    );
    let div = app.id_at(&[0]).unwrap();
    let node = app.node(&div).unwrap();
    assert!(node.style.get(StyleKey::Width).is_none());
    assert!(node.style.reads_current_color());
}

/// What native refuses of a JSON frame it refuses of a Rust app too, with JSON's message and the
/// element named: its tag before the id the app did not give it.
#[test]
#[should_panic(expected = "Scroll speed must be finite and greater than zero on Scroll ")]
fn a_scroll_speed_json_refuses_is_refused_in_a_rust_app() {
    let _ = Headless::new(|| view! { <Scroll speed={0.0}>"a"</Scroll> }, None);
}

#[test]
fn a_font_change_reaches_the_text_inheriting_it() {
    let size = slot::<i32>();
    let handle = size.clone();
    let mut app = Headless::new(
        move || {
            let size = signal(14);
            handle.set(Some(size));
            view! { <div style={{ fontSize: move || size.get() }}><Text>"a"</Text></div> }
        },
        None,
    );
    let text = app.id_at(&[0, 0]).unwrap();
    size.get().unwrap().set(20);
    app.advance(Duration::ZERO);
    let sets = sets(app.commands());
    let set = sets
        .iter()
        .find(|set| &*set.id == text.as_str())
        .expect("the text is set");
    assert_eq!(
        set.style
            .as_ref()
            .unwrap()
            .iter()
            .find(|(key, _)| key.name() == "fontSize")
            .map(|(key, value)| value.to_json(key)),
        Some(json!(20))
    );
    assert_eq!(style(&app.node(&text).unwrap(), "fontSize"), json!(20));
}

#[test]
fn classes_compile_under_the_style() {
    let names = slot::<String>();
    let handle = names.clone();
    let mut app = Headless::new(
        move || {
            let width = signal(30);
            let names = signal("p-4".to_string());
            handle.set(Some(names));
            view! {
                <div>
                    <div id="a" class="p-2 hover:opacity-50" style={{ width: width, padding: 3 }} />
                    <div id="b" class={move || names.get()} />
                </div>
            }
        },
        None,
    );
    let a = app.node("a").unwrap();
    assert_eq!(style(&a, "padding"), json!(3), "the style's keys win");
    assert_eq!(style(&a, "width"), json!(30));
    assert_eq!(
        style(&a, "hover"),
        json!({ "opacity": 0.5 }),
        "a class variant the style leaves alone"
    );
    assert_eq!(style(&app.node("b").unwrap(), "padding"), json!(16));
    names.get().unwrap().set("p-1".to_string());
    app.advance(Duration::ZERO);
    assert_eq!(style(&app.node("b").unwrap(), "padding"), json!(4));
}

#[test]
fn show_switches_branches_with_one_mutation_batch() {
    let shown = slot::<bool>();
    let handle = shown.clone();
    let mut app = Headless::new(
        move || {
            let shown = signal(true);
            handle.set(Some(shown));
            view! {
                <Column>
                    <Show when={move || shown.get()} fallback={|| view! { <Text>"off"</Text> }}>
                        <Text>"on"</Text>
                    </Show>
                    <Text>"tail"</Text>
                </Column>
            }
        },
        None,
    );
    let column = app.id_at(&[0]).unwrap();
    let on = app.id_at(&[0, 0]).unwrap();
    let tail = app.id_at(&[0, 1]).unwrap();
    assert_eq!(app.node(&on).unwrap().text, "on");
    shown.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    let mutations = mutations(app.commands());
    let [
        TreeMutation::Create { node },
        TreeMutation::Children { id, children },
        TreeMutation::Remove { id: removed },
    ] = &mutations[..]
    else {
        panic!("create, children, remove: {mutations:?}")
    };
    assert_eq!(node.text, "off");
    assert_eq!(id, &column);
    assert_eq!(children, &[node.id.clone(), tail.clone()]);
    assert_eq!(removed, &on);
    shown.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    assert!(
        app.commands().is_empty(),
        "the same condition switches nothing"
    );
}

fn list(items: Rc<Cell<Option<Signal<Vec<i32>>>>>) -> impl FnOnce() -> Node {
    move || {
        let rows = signal(vec![1, 2, 3]);
        items.set(Some(rows));
        view! {
            <Column>
                <For each={move || rows.get()} key={|row: &i32| *row}>
                    {|row: i32| view! { <Text>"row "{row}</Text> }}
                </For>
            </Column>
        }
    }
}

#[test]
fn a_keyed_list_moves_rows_without_rebuilding_them() {
    let items = slot::<Vec<i32>>();
    let mut app = Headless::new(list(items.clone()), None);
    let ids: Vec<String> = (0..3)
        .map(|index| app.id_at(&[0, index]).unwrap())
        .collect();
    assert_eq!(app.node(&ids[2]).unwrap().text, "row 3");
    compiled();
    items.get().unwrap().set(vec![3, 1, 2]);
    app.advance(Duration::ZERO);
    let mutations = mutations(app.commands());
    assert_eq!(compiled(), 0, "moved rows compile nothing");
    let [TreeMutation::Children { children, .. }] = &mutations[..] else {
        panic!("one children list: {mutations:?}")
    };
    assert_eq!(children, &[ids[2].clone(), ids[0].clone(), ids[1].clone()]);
}

#[test]
fn a_keyed_list_creates_and_removes_only_what_changed() {
    let items = slot::<Vec<i32>>();
    let mut app = Headless::new(list(items.clone()), None);
    let ids: Vec<String> = (0..3)
        .map(|index| app.id_at(&[0, index]).unwrap())
        .collect();
    let elements = dom::with(|dom| dom.len());
    let reactive = live_nodes();
    items.get().unwrap().set(vec![1, 3, 4]);
    app.advance(Duration::ZERO);
    let mutations = mutations(app.commands());
    let [
        TreeMutation::Create { node },
        TreeMutation::Children { children, .. },
        TreeMutation::Remove { id },
    ] = &mutations[..]
    else {
        panic!("create, children, remove: {mutations:?}")
    };
    assert_eq!(node.text, "row 4");
    assert_eq!(children, &[ids[0].clone(), ids[2].clone(), node.id.clone()]);
    assert_eq!(id, &ids[1]);
    assert_eq!(
        dom::with(|dom| dom.len()),
        elements,
        "one row went, one came"
    );
    assert_eq!(live_nodes(), reactive, "the gone row's owner went with it");
}

thread_local! {
    static DROPS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A value a handler holds, noting the elements left when it drops (which reads the arena: a drop
/// under its borrow would panic); `"panics"` then panics.
struct Noted(&'static str);

impl Drop for Noted {
    fn drop(&mut self) {
        let elements = dom::with(|dom| dom.len());
        DROPS.with(|drops| drops.borrow_mut().push(format!("{} {elements}", self.0)));
        if self.0 == "panics" {
            panic!("a handler's value panics as it drops");
        }
    }
}

#[test]
fn what_gone_elements_held_of_the_app_drops_after_them_children_first_and_a_panic_there_leaves_the_arena_whole()
 {
    let mut app = Headless::new(
        || {
            let (a, inner, b, panics) = (Noted("a"), Noted("inner"), Noted("b"), Noted("panics"));
            view! {
                <Column>
                    <Pressable id="a" onClick={move |_| { let _held = &a; }}>
                        <Pressable onClick={move |_| { let _held = &inner; }}><Text>"x"</Text></Pressable>
                    </Pressable>
                    <Pressable id="b" onClick={move |_| { let _held = &b; }}>
                        <Pressable onClick={move |_| { let _held = &panics; }}><Text>"y"</Text></Pressable>
                    </Pressable>
                </Column>
            }
        },
        None,
    );
    let key = |id: &str| dom::with(|dom| dom.key_of(id)).unwrap();
    let (a, b) = (key("a"), key("b"));
    let all = dom::with(|dom| dom.len());
    dom::dispose(&[a]);
    let left = dom::with(|dom| dom.len());
    assert_eq!(
        DROPS.with(|drops| drops.take()),
        [format!("inner {left}"), format!("a {left}")]
    );
    let panicked = std::panic::catch_unwind(|| dom::dispose(&[b]));
    assert!(panicked.is_err());
    let after = dom::with(|dom| dom.len());
    assert_eq!(after, left - (all - left), "b's subtree went whole");
    assert_eq!(
        DROPS.with(|drops| drops.take()),
        [format!("panics {after}"), format!("b {after}")],
        "the rest still drops"
    );
    assert!(dom::with(|dom| dom.key_of("b")).is_none());
    app.advance(Duration::ZERO);
    let removed: Vec<String> = mutations(app.commands())
        .into_iter()
        .filter_map(|mutation| match mutation {
            TreeMutation::Remove { id } => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(removed, ["a", "b"]);
}

#[test]
fn a_controlled_input_follows_its_value() {
    let mut app = Headless::new(
        || {
            let text = signal(String::new());
            view! { <Input value={move || text.get()} onChange={move |value: String| text.set(value.to_uppercase())} /> }
        },
        None,
    );
    let input = app.id_at(&[0]).unwrap();
    app.send(
        Event::Change(TextValue {
            id: input.clone(),
            value: "abc".into(),
            edits: None,
        }),
        false,
    );
    let commands = app.commands();
    let [Command::Patch { nodes }] = &commands[..] else {
        panic!("one patch: {commands:?}")
    };
    assert_eq!(nodes[0].extra().value.as_deref(), Some("ABC"));
    app.send(
        Event::Change(TextValue {
            id: input,
            value: "ABC".into(),
            edits: None,
        }),
        false,
    );
    assert!(
        app.commands().is_empty(),
        "the field shows its value already"
    );
}

#[test]
fn a_field_whose_handler_keeps_its_value_goes_back_to_it() {
    let mut app = Headless::new(|| view! { <Input value="fixed" onChange={|_| {}} /> }, None);
    let input = app.id_at(&[0]).unwrap();
    app.send(
        Event::Change(TextValue {
            id: input,
            value: "fixedx".into(),
            edits: None,
        }),
        false,
    );
    let commands = app.commands();
    let [Command::Patch { nodes }] = &commands[..] else {
        panic!("one patch: {commands:?}")
    };
    assert_eq!(nodes[0].extra().value.as_deref(), Some("fixed"));
}

#[test]
fn a_button_holding_elements_is_a_pressable_row() {
    let mut app = Headless::new(
        || view! { <Button variant="destructive" size="sm">"Delete "<Text>"now"</Text></Button> },
        None,
    );
    let button_id = app.id_at(&[0]).unwrap();
    let button = app.node(&button_id).unwrap();
    assert_eq!(button.kind_name(), "pressable");
    assert_eq!(style(&button, "direction"), json!("row"));
    assert_eq!(style(&button, "height"), json!(32));
    assert_eq!(style(&button, "background"), json!("#dc2626"));
    let [label, text] = &button.children[..] else {
        panic!("a run and a text: {button:?}")
    };
    assert_eq!(label.text, "Delete");
    assert_eq!(
        style(label, "foreground"),
        json!("#ffffff"),
        "the label takes the button's ink"
    );
    assert_eq!(style(text, "fontWeight"), json!(500));
    let control = button
        .extra()
        .control
        .as_deref()
        .expect("a composed button is a control");
    assert_eq!(
        (control.role.as_str(), control.label.as_str()),
        ("button", "Delete now")
    );
}

#[test]
fn a_composed_label_follows_its_text_and_a_disabled_button_inks_it_dim() {
    let word = slot::<&'static str>();
    let handle = word.clone();
    let mut app = Headless::new(
        move || {
            let word = signal("now");
            handle.set(Some(word));
            view! { <Button disabled>"Delete "<Text>{move || word.get()}</Text></Button> }
        },
        None,
    );
    let button_id = app.id_at(&[0]).unwrap();
    let text = &app.node(&button_id).unwrap().children[1];
    assert_eq!(
        style(text, "foreground"),
        json!("#a1a1aa"),
        "the disabled ink"
    );
    word.get().unwrap().set("later");
    app.advance(Duration::ZERO);
    let button = app.node(&button_id).unwrap();
    assert_eq!(
        button.extra().control.as_ref().unwrap().label,
        "Delete later"
    );
}

#[test]
fn a_glass_button_is_a_capsule_of_glass() {
    let mut app = Headless::new(
        || {
            view! {
                <Row>
                    <Button glass={true}>"Go"</Button>
                    <Button glass={GlassOptions::new().appearance("dark")} variant="destructive">"Stop"</Button>
                </Row>
            }
        },
        None,
    );
    let row = app.id_at(&[0]).unwrap();
    let row = app.node(&row).unwrap();
    let [plain, red] = &row.children[..] else {
        panic!("two buttons: {row:?}")
    };
    assert_eq!(style(plain, "radius"), json!(18));
    assert_eq!(style(plain, "padding"), json!({ "left": 16, "right": 16 }));
    assert_eq!(style(plain, "fontWeight"), json!(600));
    assert_eq!(
        style(plain, "foreground"),
        json!("#18181b"),
        "theme-following glass takes the theme's ink"
    );
    assert_eq!(style(plain, "glass")["refraction"], json!(30));
    assert_eq!(style(plain, "hover")["glass"]["refraction"], json!(36));
    assert_eq!(
        style(red, "foreground"),
        json!("#ffffff"),
        "tinted glass inks white"
    );
    assert_eq!(style(red, "glass")["highlight"], json!(0.6));
}

#[test]
fn window_options_change_while_it_runs() {
    let title = slot::<&'static str>();
    let handle = title.clone();
    let mut app = Headless::new(
        move || {
            let title = signal("First");
            handle.set(Some(title));
            view! { <Window title={move || title.get().to_string()} maxWidth={900}><Text>"x"</Text></Window> }
        },
        None,
    );
    app.commands();
    title.get().unwrap().set("Second");
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::WindowTitle { title }] if title == "Second"),
        "{commands:?}"
    );
    assert_eq!(compiled(), 0, "a window option compiles no node");
}

#[test]
fn the_document_follows_every_window_option_its_background_and_the_root_id() {
    let flag = slot::<bool>();
    let handle = flag.clone();
    let mut app = Headless::new(
        move || {
            let on = signal(false);
            handle.set(Some(on));
            view! {
                <Window
                    id={move || if on.get() { "b" } else { "a" }.to_string()}
                    visible={move || !on.get()}
                    width={move || if on.get() { 500.0 } else { 900.0 }}
                    style={move || Style::new().with(StyleKey::Background, if on.get() { "#ff0000" } else { "#00ff00" })}
                >
                    <Text>"x"</Text>
                </Window>
            }
        },
        None,
    );
    let first = app.document();
    assert_eq!(
        (
            &first["window"]["visible"],
            &first["window"]["width"],
            &first["root"]["id"]
        ),
        (&json!(true), &json!(900), &json!("a"))
    );
    app.commands();
    flag.get().unwrap().set(true);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::Update { root } if root.id == "b")),
        "the root goes whole under its new id: {commands:?}"
    );
    let next = app.document();
    assert_eq!(
        (
            &next["window"]["visible"],
            &next["window"]["width"],
            &next["window"]["background"]
        ),
        (&json!(false), &json!(500), &json!("#ff0000"))
    );
    assert_eq!(
        (&next["root"]["id"], &next["root"]["children"]),
        (&json!("b"), &first["root"]["children"])
    );
}

#[test]
fn the_theme_changes_while_the_app_runs() {
    let dark = slot::<bool>();
    let handle = dark.clone();
    let mut app = Headless::new(
        move || {
            let dark = signal(false);
            handle.set(Some(dark));
            let theme = move || {
                if dark.get() {
                    ThemeChoice::DARK
                } else {
                    ThemeChoice::LIGHT
                }
            };
            view! { <Window theme={theme}><Text>"x"</Text></Window> }
        },
        None,
    );
    app.commands();
    dark.get().unwrap().set(true);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert!(commands.iter().any(|command| matches!(command, Command::WindowColorScheme { color_scheme } if color_scheme.dark())));
    let window = app.id_at(&[]).unwrap();
    let window = app.node(&window).unwrap();
    assert_eq!(style(&window, "background"), json!("#09090b"));
    assert_eq!(style(&window.children[0], "foreground"), json!("#fafafa"));
}

#[test]
fn a_system_theme_follows_the_system() {
    let mut app = Headless::new(
        || view! { <Window theme="system"><Text>"x"</Text></Window> },
        None,
    );
    let window = app.id_at(&[]).unwrap();
    assert_eq!(
        style(&app.node(&window).unwrap(), "background"),
        json!("#fafafa"),
        "a headless system is light"
    );
    let appearance = tarve_native::host::SystemAppearance {
        accent_color: None,
        color_scheme: "dark",
    };
    app.send(Event::SystemAppearance(appearance), false);
    assert_eq!(
        style(&app.node(&window).unwrap(), "background"),
        json!("#09090b")
    );
}

#[test]
fn spread_takes_any_prop_of_the_element() {
    let mut app = Headless::new(
        || {
            let attributes = Attributes::<ButtonTag>::new()
                .with(|p| p.variant("outline").id("go"))
                .with(|p| p.disabled(true));
            view! { <Button {...attributes}>"Go"</Button> }
        },
        None,
    );
    let button = app.node("go").expect("the spread id names the node");
    assert_eq!(
        style(&button, "borderWidth"),
        json!(1),
        "the spread variant"
    );
    assert!(button.disabled);
}

#[test]
fn an_id_names_the_node_and_the_app_addresses_it() {
    let mut app = Headless::new(
        || {
            view! {
                <div>
                    <Input id="name" />
                    <Button id="go" onClick={|_| crate::send(Command::Focus { id: "name".into(), prevent_scroll: false })}>"Go"</Button>
                </div>
            }
        },
        None,
    );
    assert_eq!(app.id_at(&[0, 0]).as_deref(), Some("name"));
    app.commands();
    app.send(Event::Click(Click::of("go")), true);
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::Focus { id, .. }, Command::Patch { nodes }] if id == "name" && nodes.is_empty()),
        "{commands:?}"
    );
}

#[test]
fn a_wheel_handler_tells_native_whether_it_took_the_turn() {
    use tarve_native::host::{WheelEvent, WheelTurn};
    let mut app = Headless::new(
        || view! { <div id="area" onWheel={|wheel: &Wheel| if wheel.delta_y > 0.0 { wheel.prevent_default() }}>"w"</div> },
        None,
    );
    assert_eq!(
        app.node("area").unwrap().pointer_handlers,
        tarve_native::host::pointer_handlers::WHEEL
    );
    app.commands();
    for (delta_y, seq) in [(5.0, 1), (-5.0, 2)] {
        let turn = WheelTurn {
            delta_x: 0.0,
            delta_y,
            seq,
        };
        app.send(
            Event::Wheel(WheelEvent {
                id: "area".into(),
                details: NO_POINTER,
                turn,
            }),
            false,
        );
    }
    let commands = app.commands();
    assert!(
        matches!(
            &commands[..],
            [
                Command::WheelResult {
                    seq: 1,
                    consumed: true
                },
                Command::WheelResult {
                    seq: 2,
                    consumed: false
                }
            ]
        ),
        "{commands:?}"
    );
}

#[test]
fn a_drag_reaches_its_source_and_its_targets() {
    use tarve_native::host::{DragDrop, DragStart, Frequent};
    let log = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = log.clone();
    let mut app = Headless::new(
        move || {
            let (start, end, enter, dropped) =
                (seen.clone(), seen.clone(), seen.clone(), seen.clone());
            view! {
                <div>
                    <div id="card" draggable onDragStart={move |p: Point| start.borrow_mut().push(format!("start {}", p.x))}
                        onDragEnd={move |e: DragEnd| end.borrow_mut().push(format!("end {:?} {}", e.target, e.cancelled))}>"card"</div>
                    <div id="bin" onDragEnter={move |source: String| enter.borrow_mut().push(format!("enter {source}"))}
                        onDrop={move |e: DropEvent| dropped.borrow_mut().push(format!("drop {} {}", e.source, e.x))}>"bin"</div>
                </div>
            }
        },
        None,
    );
    assert!(
        app.node("bin").unwrap().drop_target,
        "drop handlers make a drop target"
    );
    app.send(
        Event::DragStart(DragStart {
            id: "card".into(),
            x: 1.0,
            y: 1.0,
        }),
        false,
    );
    app.send(
        Event::Frequent(Frequent::DragMove {
            id: "card".into(),
            x: 5.0,
            y: 5.0,
            over: Some("bin".into()),
        }),
        false,
    );
    app.send(
        Event::Drop(DragDrop {
            id: "card".into(),
            target: Some("bin".into()),
            x: 9.0,
            y: 9.0,
        }),
        false,
    );
    assert_eq!(
        *log.borrow(),
        [
            "start 1",
            "enter card",
            "drop card 9",
            "end Some(\"bin\") false"
        ]
    );
}

#[test]
fn escape_goes_to_the_focused_field_else_to_the_topmost_overlay() {
    use tarve_native::host::Escape;
    let log = Rc::new(std::cell::RefCell::new(Vec::<&'static str>::new()));
    let seen = log.clone();
    let mut app = Headless::new(
        move || {
            let (field, first, top) = (seen.clone(), seen.clone(), seen.clone());
            view! {
                <div>
                    <Input id="field" onEscape={move || field.borrow_mut().push("field")} />
                    <div onEscape={move || first.borrow_mut().push("first")}>"a"</div>
                    <div onEscape={move || top.borrow_mut().push("top")}>"b"</div>
                </div>
            }
        },
        None,
    );
    app.send(
        Event::Escape(Escape {
            target: Some("field".into()),
        }),
        false,
    );
    app.send(Event::Escape(Escape { target: None }), false);
    assert_eq!(*log.borrow(), ["field", "top"]);
}

#[test]
fn a_type_of_the_app_is_a_prop_value() {
    #[derive(Clone, PartialEq, Debug)]
    enum Filter {
        All,
        Done,
    }
    crate::prop_value!(Filter);
    fn takes(prop: impl IntoProp<Prop<Filter>>) -> Prop<Filter> {
        prop.into_prop()
    }
    assert!(matches!(takes(Filter::Done), Prop::Static(Filter::Done)));
    let owner = crate::Owner::root();
    owner.run(|| assert!(takes(signal(Filter::All)).is_dynamic()));
    owner.dispose();
}

#[test]
fn a_window_root_opens_with_its_options() {
    let mut app = Headless::new(
        || view! { <Window title="Hi" width={400} height={300} theme={darkTheme}><Row gap={4}>"x"</Row></Window> },
        None,
    );
    let document = app.document();
    assert_eq!(document["window"]["title"], json!("Hi"));
    assert_eq!(document["window"]["width"], json!(400));
    assert_eq!(document["window"]["minWidth"], json!(400));
    assert_eq!(document["window"]["colorScheme"], json!("dark"));
    assert_eq!(document["window"]["background"], json!("#09090b"));
    let row_id = app.id_at(&[0]).unwrap();
    let row = app.node(&row_id).unwrap();
    assert_eq!(row.kind_name(), "row");
    assert_eq!(style(&row, "gap"), json!(4));
    assert_eq!(style(&row, "align"), json!("center"));
}

#[test]
fn the_window_background_is_its_roots_with_the_variants_that_hold() {
    // As Chrome paints the canvas: a deliberate difference from TSX (components/window.rs).
    let mut app = Headless::new(
        || view! { <Window title="w" width={800} height={600} style={{ landscape: { background: "#123456" } }}>"x"</Window> },
        None,
    );
    assert_eq!(app.document()["window"]["background"], json!("#123456"));
}

/// The window's background, its root's background and layers, and the background of its `box`.
fn window_paint<V: View + 'static>(view: impl FnOnce() -> V + 'static) -> [Value; 4] {
    let mut app = Headless::new(view, None);
    let document = app.document();
    let root = &document["root"]["style"];
    let own = app
        .node("box")
        .map_or(Value::Null, |node| style(&node, "background"));
    [
        document["window"]["background"].clone(),
        root["background"].clone(),
        root["backgroundLayers"].clone(),
        own,
    ]
}

#[test]
fn a_gradient_paints_over_the_colour_the_window_has_without_one() {
    // As over the canvas in Chrome: native clears the window with its root's colour.
    for backdrop in ["none", "transparent", "mica", "blur"] {
        let [plain, ..] =
            window_paint(move || view! { <Window backdrop={backdrop}><Text>"x"</Text></Window> });
        let [window, root, layers, gradient] = window_paint(move || {
            view! {
                <Window backdrop={backdrop} class="bg-gradient-to-b from-black/60 to-transparent"><div id="box" class="bg-gradient-to-b from-black/60 to-transparent" /></Window>
            }
        });
        assert_eq!(
            [&window, &root, &layers],
            [&plain, &plain, &json!([gradient])],
            "{backdrop}"
        );
    }
    let [window, root, layers, gradient] = window_paint(
        || view! { <Window class="bg-[linear-gradient(to_right,red,blue)]"><div id="box" class="bg-[linear-gradient(to_right,red,blue)]" /></Window> },
    );
    assert_eq!(
        [&window, &root, &layers],
        [&json!("#fafafa"), &json!("#fafafa"), &json!([gradient])]
    );
    let [window, root, layers, gradient] = window_paint(|| {
        view! {
            <Window style={{ background: "linear-gradient(to right, red, blue)" }}><div id="box" style={{ background: "linear-gradient(to right, red, blue)" }} /></Window>
        }
    });
    assert_eq!(
        [&window, &root, &layers],
        [&json!("#fafafa"), &json!("#fafafa"), &json!([gradient])]
    );
}

#[test]
fn a_state_background_takes_the_place_of_a_window_gradient_as_on_a_div() {
    // As window_paint's root, its state styles as native holds them.
    fn states<V: View + 'static>(view: impl FnOnce() -> V + 'static) -> Value {
        let mut app = Headless::new(view, None);
        let root = app.id_at(&[]).unwrap();
        app.node(&root).unwrap().style.to_json()
    }
    let blue = json!({"type":"linear","to":"bottom","stops":[{"color":"#2b7fff","offset":0},{"color":"#2b7fff","offset":1}]});
    // A gradient state paints over the window's own colour, as the base does.
    let style = states(
        || view! { <Window class="bg-gradient-to-b from-blue-500 to-blue-500 hover:from-red-500"><Text>"x"</Text></Window> },
    );
    let red = json!({"type":"linear","to":"bottom","stops":[{"color":"#fb2c36","offset":0},{"color":"#00000000","offset":1}]});
    assert_eq!(
        style["hover"],
        json!({"background":"#fafafa","backgroundLayers":[red]})
    );
    // A colour state hides the gradient with an empty list, and keeps the layers above it.
    let style = states(
        || view! { <Window class="bg-gradient-to-b from-blue-500 to-blue-500 hover:bg-red-500"><Text>"x"</Text></Window> },
    );
    assert_eq!(
        style["hover"],
        json!({"background":"#fb2c36","backgroundLayers":[]})
    );
    let style = states(
        || view! { <Window class="bg-gradient-to-b from-blue-500 to-blue-500 inactive:bg-red-500"><Text>"x"</Text></Window> },
    );
    assert_eq!(
        style["inactive"],
        json!({"background":"#fb2c36","backgroundLayers":[]})
    );
    let style = states(|| {
        view! {
            <Window class="bg-gradient-to-b from-blue-500 to-blue-500" style={{ backgroundLayers: ["#00ff0080"], hover: { background: "#ff0000" } }}><Text>"x"</Text></Window>
        }
    });
    assert_eq!(
        style["hover"],
        json!({"background":"#ff0000","backgroundLayers":["#00ff0080"]})
    );
    // Layers alone lie over the gradient.
    let style = states(
        || view! { <Window class="bg-gradient-to-b from-blue-500 to-blue-500" style={{ active: { backgroundLayers: ["#ff000080"] } }}><Text>"x"</Text></Window> },
    );
    assert_eq!(
        style["active"],
        json!({"backgroundLayers":["#ff000080", blue]})
    );
    // A window of one colour keeps its states as written.
    let style =
        states(|| view! { <Window class="bg-red-500 hover:bg-blue-500"><Text>"x"</Text></Window> });
    assert_eq!(style["hover"], json!({"background":"#2b7fff"}));
}

#[test]
fn the_colour_native_clears_the_window_with_follows_its_background_as_it_changes() {
    // Native clears the window with its root's colour, else with the window's as it opened (no
    // command changes that one): under a gradient the root holds the colour a fresh open has.
    const GRADIENT: &str = "bg-gradient-to-b from-red-500/50 to-transparent";
    let phases = [
        ("bg-red-500", false),
        (GRADIENT, false),
        ("bg-blue-500", false),
        (GRADIENT, false),
        (GRADIENT, true),
        (GRADIENT, false),
    ];
    let render = |phase: Signal<(&'static str, bool)>| {
        let theme = move || {
            if phase.get().1 {
                ThemeChoice::DARK
            } else {
                ThemeChoice::LIGHT
            }
        };
        view! { <Window theme={theme} class={move || phase.get().0}><Text>"x"</Text></Window> }
    };
    let held = slot::<(&'static str, bool)>();
    let shared = held.clone();
    let mut app = Headless::new(
        move || {
            let phase = signal(phases[0]);
            shared.set(Some(phase));
            render(phase)
        },
        None,
    );
    let root = app.id_at(&[]).unwrap();
    let mut cleared = Vec::new();
    for phase in &phases[1..] {
        held.get().unwrap().set(*phase);
        app.advance(Duration::ZERO);
        cleared.push(style(&app.node(&root).unwrap(), "background"));
    }
    drop(app);
    for (&phase, cleared) in phases[1..].iter().zip(cleared) {
        let opened =
            Headless::new(move || render(signal(phase)), None).document()["window"]["background"]
                .clone();
        assert_eq!(cleared, opened, "{phase:?}");
    }
}

#[test]
fn breakpoints_follow_the_viewport() {
    let mut app = Headless::new(
        || view! { <div style={{ padding: 1, md: { padding: 2 } }}>"b"</div> },
        Some((500.0, 400.0)),
    );
    let div = app.id_at(&[0]).unwrap();
    assert_eq!(style(&app.node(&div).unwrap(), "padding"), json!(1));
    app.resize(900.0, 400.0);
    assert_eq!(style(&app.node(&div).unwrap(), "padding"), json!(2));
}

#[test]
fn mounts_run_once_the_first_frame_is_sent() {
    let mounted = Rc::new(Cell::new(0));
    let seen = mounted.clone();
    let app = Headless::new(
        move || {
            on_mount(move || seen.set(seen.get() + 1));
            view! { <Text>"m"</Text> }
        },
        None,
    );
    assert_eq!(mounted.get(), 1);
    drop(app);
}

#[test]
fn dropping_the_app_disposes_everything() {
    let elements = dom::with(|dom| dom.len());
    let reactive = live_nodes();
    let items = slot::<Vec<i32>>();
    let app = Headless::new(list(items), None);
    assert!(dom::with(|dom| dom.len()) > elements);
    drop(app);
    assert_eq!(dom::with(|dom| dom.len()), elements);
    assert_eq!(live_nodes(), reactive);
}

#[cfg(feature = "testing")]
#[test]
fn the_surface_comes_from_the_tables() {
    let surface = crate::surface::describe();
    assert!(surface["elements"]["div"]["props"]["onClick"].is_object());
    assert!(surface["elements"]["p"]["props"]["children"].is_object());
    let button = &surface["components"]["Button"]["props"];
    assert_eq!(
        button["variant"]["values"],
        json!(["default", "secondary", "outline", "ghost", "destructive"])
    );
    assert!(button["style"].is_object() && button["children"].is_object());
    assert!(
        surface["components"]["Input"]["props"]["type"].is_object(),
        "raw identifiers lose their r#"
    );
    assert!(
        surface["components"]["Window"]["props"]["gap"].is_object(),
        "a Window takes the container props"
    );
    let has = |group: &str, name: &str| {
        surface[group]
            .as_array()
            .is_some_and(|names| names.contains(&json!(name)))
    };
    assert!(has("events", "onClick") && has("events", "onChange"));
    assert!(has("functions", "signal") && has("classes", "Signal") && has("values", "darkTheme"));
    assert!(has("appOptions", "keep_running"));
}

/// rust/parity's div/variants scenario, as generated, but for `even: { radius: { topLeft: 9 } }`:
/// `view!` lowers an object under a key that is no state or variant as a nested style, and
/// `topLeft` is no style key.
fn s_variants() -> impl View {
    view! {
    <Window title="variants" width={900} height={600} theme={darkTheme}><Column gap={4}>{[0, 1, 2, 3].iter().map(move |i| <div key={i} style={{ padding: 8, background: "#111111", first: { padding: { top: 20 } }, last: { background: "#222222" }, odd: { radius: 4 }, even: { radius: 9 } }}><Text style={{ fontSize: 12, sm: { fontSize: 13 }, md: { fontSize: 16 }, lg: { fontSize: 20 }, xl: { fontSize: 22 }, "2xl": { fontSize: 24 }, dark: { foreground: "#eeeeee", hover: { foreground: "#ffffff" } } }}>"Row "{i}</Text></div>)}</Column></Window>
        }
}

/// rust/parity's Button/counter scenario, as generated.
fn s_counter() -> impl View {
    let count = signal(0);
    view! {
    <Window title="Button/counter" width={800} height={600}>
    <Column gap={4}><Text id="count">{count}</Text><Button id="inc" onClick={move |_| { count.update(|v| *v += 1); }}>"Increment"</Button><Button id="dec" onClick={move |_| count.update(|v| *v -= 1)}>"Decrement"</Button></Column>
    </Window>
        }
}

#[test]
fn the_parity_variants_scenario_folds_position_viewport_and_theme() {
    let mut app = Headless::new(s_variants, None);
    let document = app.document();
    let rows = &document["root"]["children"][0]["children"];
    assert_eq!(
        rows[0]["style"]["padding"],
        json!({ "top": 20, "right": 8, "bottom": 8, "left": 8 })
    );
    assert_eq!(rows[0]["style"]["radius"], json!(4));
    assert_eq!(rows[1]["style"]["radius"], json!(9));
    assert_eq!(rows[3]["style"]["background"], json!("#222222"));
    let text = &rows[2]["children"][0];
    assert_eq!(text["text"], json!("Row 2"));
    assert_eq!(
        text["style"]["fontSize"],
        json!(16),
        "900 px wide: md, not lg"
    );
    assert_eq!(text["style"]["foreground"], json!("#eeeeee"));
    assert_eq!(text["style"]["hover"], json!({ "foreground": "#ffffff" }));
    app.resize(1600.0, 600.0);
    assert_eq!(
        app.document()["root"]["children"][0]["children"][2]["children"][0]["style"]["fontSize"],
        json!(24)
    );
}

#[test]
fn the_parity_counter_scenario_counts() {
    let mut app = Headless::new(s_counter, None);
    app.fire(&[0, 1], "onClick", &[]).unwrap();
    app.fire(&[0, 1], "onClick", &[]).unwrap();
    app.fire(&[0, 2], "onClick", &[]).unwrap();
    let document = app.document();
    assert_eq!(
        document["root"]["children"][0]["children"][0]["text"],
        json!("1")
    );
    assert_eq!(document["window"]["title"], json!("Button/counter"));
}

#[test]
fn fire_reports_what_it_cannot_do() {
    let mut app = Headless::new(Counter, None);
    assert!(
        app.fire(&[0, 0], "onClick", &[]).is_err(),
        "the text has no click handler"
    );
    assert!(app.fire(&[9], "onClick", &[]).is_err());
    assert!(app.fire(&[0, 1], "onNothing", &[]).is_err());
}

fn keyed(items: Rc<Cell<Option<Signal<Vec<i32>>>>>) -> impl FnOnce() -> Node {
    move || {
        let rows = signal(vec![1, 2, 3]);
        items.set(Some(rows));
        view! {
            <Column>
                {move || rows.get().into_iter().map(|row| view! { <Text key={row}>"row "{row}</Text> })}
            </Column>
        }
    }
}

/// Keyed elements a region's run builds again in another order take their nodes over by key: native
/// gets their new order alone, and none compiles (each shows what it showed).
#[test]
fn a_keyed_element_in_a_region_moves_its_node_without_compiling() {
    let items = slot::<Vec<i32>>();
    let mut app = Headless::new(keyed(items.clone()), None);
    let ids: Vec<String> = (0..3)
        .map(|index| app.id_at(&[0, index]).unwrap())
        .collect();
    let elements = dom::with(|dom| dom.len());
    compiled();
    items.get().unwrap().set(vec![3, 1, 2]);
    app.advance(Duration::ZERO);
    let mutations = mutations(app.commands());
    assert_eq!(
        compiled(),
        0,
        "taken over elements that show the same compile nothing"
    );
    let [TreeMutation::Children { children, .. }] = &mutations[..] else {
        panic!("one children list: {mutations:?}")
    };
    assert_eq!(children, &[ids[2].clone(), ids[0].clone(), ids[1].clone()]);
    assert_eq!(
        dom::with(|dom| dom.len()),
        elements,
        "the last run's elements went"
    );
    items.get().unwrap().set(vec![3, 4]);
    app.advance(Duration::ZERO);
    assert_eq!(app.id_at(&[0, 0]).unwrap(), ids[2]);
    assert_eq!(
        app.document()["root"]["children"][0]["children"][1]["text"],
        json!("row 4")
    );
}

/// A region running again over 10,000 keyed elements keeps them all looking at each entry of
/// their parent's children once (taking each out on its own would look at half of them each time).
#[test]
fn keeping_a_regions_keyed_elements_looks_at_their_parents_children_once() {
    const N: usize = 10_000;
    let items = slot::<Vec<usize>>();
    let shared = items.clone();
    let mut app = Headless::new(
        move || {
            let rows = signal((0..N).collect::<Vec<_>>());
            shared.set(Some(rows));
            view! { <Column>{move || rows.get().into_iter().map(|row| view! { <Text key={row}>{row}</Text> })}</Column> }
        },
        None,
    );
    let ids: Vec<String> = (0..N)
        .map(|index| app.id_at(&[0, index]).unwrap())
        .collect();
    let elements = dom::with(|dom| dom.len());
    dom::UNLISTED.with(|scanned| scanned.set(0));
    items.get().unwrap().update(|rows| rows.reverse());
    app.advance(Duration::ZERO);
    let scanned = dom::UNLISTED.with(Cell::get);
    assert!(
        scanned <= 2 * N,
        "{scanned} children entries looked at to keep {N} elements"
    );
    let moved: Vec<String> = (0..N)
        .map(|index| app.id_at(&[0, index]).unwrap())
        .collect();
    assert_eq!(
        moved,
        ids.into_iter().rev().collect::<Vec<_>>(),
        "every element kept, in the new order"
    );
    assert_eq!(
        dom::with(|dom| dom.len()),
        elements,
        "the elements the run built for kept keys went"
    );
}

/// The ids of `mutations`' creates and removes, nested ones too.
fn created_and_removed(mutations: &[TreeMutation]) -> (Vec<String>, Vec<String>) {
    fn all(node: &NativeNode, ids: &mut Vec<String>) {
        ids.push(node.id.clone());
        for child in &node.children {
            all(child, ids);
        }
    }
    let (mut created, mut removed) = (Vec::new(), Vec::new());
    for mutation in mutations {
        match mutation {
            TreeMutation::Create { node } => all(node, &mut created),
            TreeMutation::Remove { id } => removed.push(id.clone()),
            _ => {}
        }
    }
    (created, removed)
}

#[test]
fn an_id_rebuilt_in_a_region_keeps_its_node_for_the_new_element() {
    let page = slot::<i32>();
    let clicked = Rc::new(Cell::new(0));
    let (shared, seen) = (page.clone(), clicked.clone());
    let mut app = Headless::new(
        move || {
            let n = signal(1);
            shared.set(Some(n));
            view! {
                <Column>
                    {move || {
                        let n = n.get();
                        let seen = seen.clone();
                        view! { <div id="pg-page" onClick={move |_| seen.set(n)}><Text>{format!("page {n}")}</Text></div> }
                    }}
                </Column>
            }
        },
        None,
    );
    assert_eq!(app.id_at(&[0, 0]).unwrap(), "pg-page");
    page.get().unwrap().set(2);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(
        structure(&commands),
        (vec![], vec![]),
        "the nodes stay, the text is set: {commands:?}"
    );
    assert_eq!(app.id_at(&[0, 0]).unwrap(), "pg-page");
    assert_eq!(
        app.document()["root"]["children"][0]["children"][0]["children"][0]["text"],
        json!("page 2")
    );
    app.fire(&[0, 0], "onClick", &[]).unwrap();
    assert_eq!(clicked.get(), 2, "the id names the new element");
}

#[test]
fn an_id_inside_a_rebuilt_row_moves_its_node_to_the_new_row() {
    let page = slot::<i32>();
    let shared = page.clone();
    let mut app = Headless::new(
        move || {
            let n = signal(1);
            shared.set(Some(n));
            view! {
                <Column>
                    {move || (1..=n.get()).map(|i| view! { <Row><Text id={format!("pg-page-{i}")}>{format!("page {i}")}</Text></Row> })}
                </Column>
            }
        },
        None,
    );
    page.get().unwrap().set(2);
    app.advance(Duration::ZERO);
    let mutations = mutations(app.commands());
    let (created, removed) = created_and_removed(&mutations);
    assert!(
        !created.contains(&"pg-page-1".to_string()) && !removed.contains(&"pg-page-1".to_string()),
        "{mutations:?}"
    );
    assert!(created.contains(&"pg-page-2".to_string()));
    assert_eq!(app.id_at(&[0, 0, 0]).unwrap(), "pg-page-1");
    assert_eq!(app.id_at(&[0, 1, 0]).unwrap(), "pg-page-2");
    assert_eq!(app.node("pg-page-2").unwrap().text, "page 2");
}

/// An element named by an id that a region's run puts under parents the same batch creates keeps
/// its node: native takes a children mutation only for a node created whole by the batch, so the
/// created parents list their children by mutation, none nested in another (the headless tree
/// refuses the batch as native does).
#[test]
fn an_id_under_parents_made_in_the_same_batch_keeps_its_node() {
    let depth = slot::<usize>();
    let shared = depth.clone();
    let mut app = Headless::new(
        move || {
            let wrap = signal(0usize);
            shared.set(Some(wrap));
            view! {
                <Column>
                    {move || match wrap.get() {
                        0 => view! { <Input id="field" /> }.into_node(),
                        1 => view! { <Row><Column><Input id="field" /></Column></Row> }.into_node(),
                        _ => view! { <Row><Column><Row><Text>"label"</Text><Input id="field" /></Row></Column></Row> }.into_node(),
                    }}
                </Column>
            }
        },
        None,
    );
    for level in [1, 2, 0, 2] {
        depth.get().unwrap().set(level);
        app.advance(Duration::ZERO);
        let mutations = mutations(app.commands());
        let (created, removed) = created_and_removed(&mutations);
        assert!(
            !created.contains(&"field".to_string()) && !removed.contains(&"field".to_string()),
            "level {level}: the node stays: {mutations:?}"
        );
        assert!(app.node("field").is_some(), "level {level}");
    }
    assert_eq!(app.id_at(&[0, 0, 0, 0, 1]).as_deref(), Some("field"));
}

/// A child created under a box while the font its ancestors pass down changes is created with the
/// new font: native takes a node its batch creates with its final properties only (no patch of it
/// in the same batch).
#[test]
fn a_child_created_as_its_font_changes_is_created_with_it() {
    let state = slot::<(f64, usize)>();
    let shared = state.clone();
    let mut app = Headless::new(
        move || {
            let now = signal((12.0, 1usize));
            shared.set(Some(now));
            view! {
                <Column style={move || Style::new().with(StyleKey::FontSize, now.get().0)}>
                    <Column><Column>{move || (0..now.get().1).map(|n| view! { <Text>{n}</Text> }).collect::<Vec<_>>()}</Column></Column>
                </Column>
            }
        },
        None,
    );
    state.get().unwrap().set((20.0, 2));
    app.advance(Duration::ZERO);
    let mutations = mutations(app.commands());
    let (created, _) = created_and_removed(&mutations);
    assert_eq!(
        created.len(),
        1,
        "the first child's node is taken over: {mutations:?}"
    );
    assert!(
        !mutations.iter().any(|mutation| matches!(mutation, TreeMutation::Patch { node } if created.contains(&node.id))),
        "a created child is not patched: {mutations:?}"
    );
    for at in 0..2 {
        let id = app.id_at(&[0, 0, 0, at]).unwrap();
        assert_eq!(
            style(&app.node(&id).unwrap(), "fontSize").as_f64(),
            Some(20.0),
            "{id}"
        );
    }
}

#[test]
fn ids_swapped_between_rebuilt_rows_follow_the_rows() {
    let order = slot::<Vec<(&'static str, &'static str)>>();
    let shared = order.clone();
    let mut app = Headless::new(
        move || {
            let rows = signal(vec![("row-a", "first"), ("row-b", "second")]);
            shared.set(Some(rows));
            view! {
                <Column>
                    {move || rows.get().into_iter().map(|(id, text)| view! { <Text id={id.to_string()}>{text}</Text> })}
                </Column>
            }
        },
        None,
    );
    order
        .get()
        .unwrap()
        .set(vec![("row-b", "first"), ("row-a", "second")]);
    app.advance(Duration::ZERO);
    let mutations = mutations(app.commands());
    let (created, removed) = created_and_removed(&mutations);
    assert!(
        created.is_empty() && removed.is_empty(),
        "both nodes stay: {mutations:?}"
    );
    assert_eq!(app.id_at(&[0, 0]).unwrap(), "row-b");
    assert_eq!(app.id_at(&[0, 1]).unwrap(), "row-a");
    assert_eq!(app.node("row-b").unwrap().text, "first");
    assert_eq!(app.node("row-a").unwrap().text, "second");
}

#[test]
fn an_id_moves_from_an_unkeyed_element_to_a_keyed_one() {
    let step = slot::<i32>();
    let shared = step.clone();
    let mut app = Headless::new(
        move || {
            let n = signal(0);
            shared.set(Some(n));
            view! {
                <Column>
                    {move || match n.get() {
                        0 => view! { <Text id="moving">"plain"</Text> },
                        n => view! { <Text key={1} id="moving">{format!("keyed {n}")}</Text> },
                    }}
                </Column>
            }
        },
        None,
    );
    step.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    assert_eq!(structure(&app.commands()), (vec![], vec![]));
    assert_eq!(app.node("moving").unwrap().text, "keyed 1");
    step.get().unwrap().set(2);
    app.advance(Duration::ZERO);
    assert_eq!(
        structure(&app.commands()),
        (vec![], vec![]),
        "the node stays"
    );
    assert_eq!(
        app.node("moving").unwrap().text,
        "keyed 2",
        "built again: its text follows"
    );
}

/// The document with every generated id (`3.0`) blanked: two renders compare by what they show.
fn shown(app: &mut Headless) -> Value {
    fn blank(value: &mut Value) {
        match value {
            Value::String(text) if crate::dom::id::key_of(text).is_some() => text.clear(),
            Value::Array(items) => items.iter_mut().for_each(blank),
            Value::Object(fields) => fields.values_mut().for_each(blank),
            _ => {}
        }
    }
    let mut document = app.document();
    blank(&mut document);
    document
}

/// A prop given as a signal at `a` then set to `b` shows what a fresh render at `b` shows.
fn follows<T: Clone + PartialEq + 'static>(
    a: T,
    b: T,
    render: impl Fn(Signal<T>) -> Node + Clone + 'static,
) {
    let held = slot::<T>();
    let (shared, build) = (held.clone(), render.clone());
    let mut moved = Headless::new(
        move || {
            let value = signal(a.clone());
            shared.set(Some(value));
            build(value)
        },
        None,
    );
    held.get().unwrap().set(b.clone());
    moved.advance(Duration::ZERO);
    let after = shown(&mut moved);
    drop(moved);
    let mut fresh = Headless::new(move || render(signal(b.clone())), None);
    let want = shown(&mut fresh);
    assert!(
        after == want,
        "unlike a fresh render: {}",
        difference(&want, &after, String::from("document"))
    );
}

/// Where two documents first differ.
fn difference(want: &Value, got: &Value, at: String) -> String {
    match (want, got) {
        (Value::Object(a), Value::Object(b)) => a
            .keys()
            .chain(b.keys())
            .find(|key| a.get(*key) != b.get(*key))
            .map_or(at.clone(), |key| {
                difference(
                    a.get(key).unwrap_or(&Value::Null),
                    b.get(key).unwrap_or(&Value::Null),
                    format!("{at}.{key}"),
                )
            }),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .position(|(a, b)| a != b)
            .map_or(at.clone(), |index| {
                difference(&a[index], &b[index], format!("{at}[{index}]"))
            }),
        _ => format!("{at}: {} != {}", short(want), short(got)),
    }
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 160 {
        format!("{}…", text.chars().take(160).collect::<String>())
    } else {
        text
    }
}

#[test]
fn modal_select_and_virtual_list_props_follow_their_signals() {
    follows(String::from("First"), String::new(), |title| {
        view! {
            <Modal id="m" open={true} title={move || title.get()} description="d">"body"</Modal>
        }
    });
    follows(
        true,
        false,
        |show| view! { <Modal id="m" open={true} showClose={move || show.get()}>"body"</Modal> },
    );
    follows(
        480.0,
        300.0,
        |width| view! { <Modal id="m" open={true} width={move || width.get()}>"body"</Modal> },
    );
    follows(
        String::from("Pick"),
        String::from("Choose"),
        |placeholder| {
            view! {
                <Select id="s" placeholder={move || placeholder.get()} options={[{ value: "a", label: "Apple" }]} />
            }
        },
    );
    follows(false, true, |glass| {
        view! {
            <Select id="s" glass={move || crate::components::Glass { options: glass.get().then(Default::default) }} options={[{ value: "a", label: "Apple" }]} />
        }
    });
    follows(20.0, 30.0, |height| {
        view! {
            <VirtualList height={100} itemHeight={move || height.get()} items={vec![1, 2, 3, 4, 5, 6, 7, 8]}
                keyForItem={|item: &i32, _| *item} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} />
        }
    });
}

#[test]
fn a_composite_follows_its_elements_own_props_only_when_they_change() {
    let runs = Rc::new(Cell::new(0));
    let (busy, wide) = (slot::<bool>(), slot::<f64>());
    let (seen, busy_slot, wide_slot) = (runs.clone(), busy.clone(), wide.clone());
    let mut app = Headless::new(
        move || {
            let (off, width) = (signal(false), signal(10.0));
            busy_slot.set(Some(off));
            wide_slot.set(Some(width));
            let seen = seen.clone();
            view! {
                <Column>
                    {crate::props::create(Row, move |p| {
                        let p = p.disabled(move || off.get()).style(crate::__private::style! { width: move || width.get() });
                        let disabled = p.element().watched(crate::dom::El::is_disabled);
                        let seen = seen.clone();
                        p.children(move || move || {
                            seen.set(seen.get() + 1);
                            if disabled.get() { "off" } else { "on" }
                        })
                    })}
                    {crate::props::create(Row, |p| {
                        let fixed = p.element().watched(crate::dom::El::is_disabled);
                        assert!(!fixed.is_dynamic(), "fixed props stay fixed");
                        p
                    })}
                </Column>
            }
        },
        None,
    );
    assert_eq!(runs.get(), 1);
    wide.get().unwrap().set(20.0);
    app.advance(Duration::ZERO);
    assert_eq!(
        runs.get(),
        1,
        "a width change reruns nothing that reads disabled"
    );
    busy.get().unwrap().set(true);
    app.advance(Duration::ZERO);
    assert_eq!(runs.get(), 2);
    assert_eq!(
        app.document()["root"]["children"][0]["children"][0]["children"][0]["text"],
        json!("off")
    );
}

#[test]
fn a_composite_takes_a_reactive_disabled_off_its_element() {
    let busy = slot::<bool>();
    let shared = busy.clone();
    let mut app = Headless::new(
        move || {
            let off = signal(false);
            shared.set(Some(off));
            view! {
                <Column>
                    {crate::props::create(Row, move |p| {
                        let p = p.id("outer").disabled(move || off.get());
                        let taken = crate::elements::attrs::take_disabled(p.element().key());
                        p.children(move || crate::props::create(Pressable, move |inner| inner.id("inner").disabled(move || taken.get())))
                    })}
                </Column>
            }
        },
        None,
    );
    busy.get().unwrap().set(true);
    app.advance(Duration::ZERO);
    assert!(
        app.node("inner").unwrap().disabled,
        "the taken prop drives the inner element"
    );
    assert!(
        !app.node("outer").unwrap().disabled,
        "and no longer the element it was given to"
    );
}

#[test]
fn a_select_follows_a_reactive_disabled() {
    follows(false, true, |off| {
        view! {
            <Select id="s" disabled={move || off.get()} options={[{ value: "a", label: "Apple" }]} />
        }
    });
}

#[test]
fn what_is_drawn_over_the_window_comes_when_first_asked_and_after_its_content() {
    fn banner() -> Node {
        view! { <Text id="over">"over"</Text> }
    }
    let mut app = Headless::new(
        || view! { <Column id="content"><Text>"app"</Text></Column> },
        None,
    );
    assert_eq!(
        app.document()["root"]["children"].as_array().unwrap().len(),
        1,
        "nothing until asked"
    );
    crate::components::window::over_window(banner);
    crate::components::window::over_window(banner);
    app.advance(Duration::ZERO);
    let children = app.document()["root"]["children"].clone();
    assert_eq!(
        children.as_array().unwrap().len(),
        2,
        "once, however often asked"
    );
    assert_eq!(children[1]["id"], json!("over"));
}

/// The `gap` the Column with id `c` shows.
fn shown_gap(app: &mut Headless) -> Option<f64> {
    app.node("c")
        .unwrap()
        .style
        .to_json()
        .get("gap")
        .and_then(Value::as_f64)
}

#[test]
fn a_style_key_prop_comes_back_when_a_reactive_style_stops_setting_its_key() {
    let sets = slot::<bool>();
    for gap_first in [true, false] {
        let shared = sets.clone();
        let mut app = Headless::new(
            move || {
                let with_gap = signal(true);
                shared.set(Some(with_gap));
                let style = move || {
                    if with_gap.get() {
                        Style::new().with(StyleKey::Gap, 4)
                    } else {
                        Style::new().with(StyleKey::Opacity, 0.5)
                    }
                };
                crate::props::create(Column, move |p| {
                    let p = p.id("c");
                    if gap_first {
                        p.gap(18).style(style)
                    } else {
                        p.style(style).gap(18)
                    }
                })
            },
            None,
        );
        assert_eq!(
            shown_gap(&mut app),
            Some(4.0),
            "the style wins while it sets gap (gap first: {gap_first})"
        );
        sets.get().unwrap().set(false);
        app.advance(Duration::ZERO);
        assert_eq!(
            shown_gap(&mut app),
            Some(18.0),
            "the prop is back (gap first: {gap_first})"
        );
        sets.get().unwrap().set(true);
        app.advance(Duration::ZERO);
        assert_eq!(shown_gap(&mut app), Some(4.0));
    }
}

#[test]
fn a_reactive_style_key_prop_stays_under_the_own_style() {
    let gap = slot::<f64>();
    for style_first in [true, false] {
        let shared = gap.clone();
        let mut app = Headless::new(
            move || {
                let value = signal(18.0);
                shared.set(Some(value));
                let own = Style::new().with(StyleKey::Gap, 4);
                crate::props::create(Column, move |p| {
                    let p = p.id("c");
                    if style_first {
                        p.style(own).gap(move || value.get())
                    } else {
                        p.gap(move || value.get()).style(own)
                    }
                })
            },
            None,
        );
        assert_eq!(shown_gap(&mut app), Some(4.0), "style first: {style_first}");
        gap.get().unwrap().set(30.0);
        app.advance(Duration::ZERO);
        assert!(
            app.commands().is_empty(),
            "nothing visible changes (style first: {style_first})"
        );
        assert_eq!(shown_gap(&mut app), Some(4.0));
    }
}

/// TSX's `jsx` folds classes into `style`, over the props standing for style keys: a class set at
/// run time wins over such a prop whichever is written first, and a style written over the prop
/// stays over the class.
#[test]
fn a_class_wins_over_a_style_key_prop_whichever_comes_first() {
    for class_first in [true, false] {
        for style in [None, Some(6)] {
            let mut app = Headless::new(
                move || {
                    crate::props::create(Column, move |p| {
                        let p = p.id("c");
                        let class = String::from("gap-1 p-2");
                        let p = if class_first {
                            p.class(class).gap(18)
                        } else {
                            p.gap(18).class(class)
                        };
                        match style {
                            Some(gap) if !class_first => {
                                p.style(Style::new().with(StyleKey::Gap, gap))
                            }
                            _ => p,
                        }
                    })
                },
                None,
            );
            let shown = if style.is_some() && !class_first {
                6.0
            } else {
                4.0
            };
            assert_eq!(
                shown_gap(&mut app),
                Some(shown),
                "class first: {class_first}, style: {style:?}"
            );
        }
    }
    let mut app = Headless::new(
        || {
            crate::props::create(Column, |p| {
                p.id("c")
                    .gap(18)
                    .style(Style::new().with(StyleKey::Gap, 6))
                    .class(String::from("gap-1"))
            })
        },
        None,
    );
    assert_eq!(
        shown_gap(&mut app),
        Some(6.0),
        "a style written over the prop before the class stays over it"
    );
    drop(app);
    let names = slot::<String>();
    let handle = names.clone();
    let mut app = Headless::new(
        move || {
            let class = signal(String::from("p-2"));
            handle.set(Some(class));
            crate::props::create(Column, move |p| {
                p.id("c").gap(18).class(move || class.get())
            })
        },
        None,
    );
    assert_eq!(shown_gap(&mut app), Some(18.0));
    names.get().unwrap().set(String::from("gap-1"));
    app.advance(Duration::ZERO);
    assert_eq!(
        shown_gap(&mut app),
        Some(4.0),
        "a class coming to set the key wins over the prop"
    );
    names.get().unwrap().set(String::from("p-2"));
    app.advance(Duration::ZERO);
    assert_eq!(
        shown_gap(&mut app),
        Some(18.0),
        "the prop is back once the class leaves the key"
    );
}

#[test]
#[cfg(target_pointer_width = "64")]
fn an_element_stays_112_bytes() {
    assert_eq!(std::mem::size_of::<crate::dom::El>(), 112);
}

#[test]
fn reactive_on_both_sides_and_fixed_on_both_sides_keep_the_own_style_on_top() {
    let (gap, sets) = (slot::<f64>(), slot::<bool>());
    let (gap_slot, sets_slot) = (gap.clone(), sets.clone());
    let mut app = Headless::new(
        move || {
            let (value, with_gap) = (signal(18.0), signal(false));
            gap_slot.set(Some(value));
            sets_slot.set(Some(with_gap));
            crate::props::create(Column, move |p| {
                p.id("c").gap(move || value.get()).style(move || {
                    if with_gap.get() {
                        Style::new().with(StyleKey::Gap, 4)
                    } else {
                        Style::new()
                    }
                })
            })
        },
        None,
    );
    assert_eq!(shown_gap(&mut app), Some(18.0));
    gap.get().unwrap().set(20.0);
    app.advance(Duration::ZERO);
    assert_eq!(shown_gap(&mut app), Some(20.0));
    sets.get().unwrap().set(true);
    app.advance(Duration::ZERO);
    assert_eq!(shown_gap(&mut app), Some(4.0));
    sets.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    assert_eq!(shown_gap(&mut app), Some(20.0));
    drop(app);
    let mut fixed = Headless::new(
        || {
            crate::props::create(Column, |p| {
                p.id("c").gap(18).style(Style::new().with(StyleKey::Gap, 4))
            })
        },
        None,
    );
    assert_eq!(shown_gap(&mut fixed), Some(4.0));
    assert!(
        dom::with(|dom| dom
            .get(dom.key_of("c").unwrap())
            .unwrap()
            .layers()
            .is_none()),
        "fixed on both sides keeps no layer"
    );
    drop(fixed);
    let mut classed = Headless::new(
        || crate::props::create(Column, |p| p.id("c").class("gap-1").gap(18)),
        None,
    );
    assert_eq!(
        shown_gap(&mut classed),
        Some(4.0),
        "the classes are over the prop (TSX's `jsx` folds them into `style`)"
    );
}

#[cfg(feature = "testing")]
#[test]
fn scroll_describes_its_own_props() {
    let scroll = &crate::surface::describe()["components"]["Scroll"];
    for name in [
        "speed",
        "orientation",
        "followTail",
        "onScroll",
        "onScrollPosition",
        "gap",
        "children",
        "style",
        "disabled",
    ] {
        assert!(
            !scroll["props"][name].is_null(),
            "Scroll lists {name}: {scroll}"
        );
    }
}

fn MyInput() -> impl View {
    view! { <Input id="inner" /> }
}

#[test]
fn a_disabled_field_disables_the_form_controls_written_in_it() {
    let off = slot::<bool>();
    let shared = off.clone();
    let mut app = Headless::new(
        move || {
            let disabled = signal(false);
            shared.set(Some(disabled));
            crate::elements::attrs::disabling(
                Prop::Dynamic(Rc::new(move || disabled.get())),
                || {
                    view! {
                        <Column>
                            <Input id="direct" />
                            <Row>{|| view! { <Input id="nested" /> }}</Row>
                            <Input id="own" disabled={true} />
                            <MyInput />
                            <Button id="button">"Go"</Button>
                        </Column>
                    }
                },
            )
        },
        None,
    );
    let disabled = |app: &mut Headless, id: &str| app.node(id).unwrap().disabled;
    for id in ["direct", "nested", "inner", "button"] {
        assert!(!disabled(&mut app, id), "{id} starts enabled");
    }
    assert!(disabled(&mut app, "own"));
    off.get().unwrap().set(true);
    app.advance(Duration::ZERO);
    assert!(
        disabled(&mut app, "direct") && disabled(&mut app, "nested") && disabled(&mut app, "own")
    );
    assert!(
        !disabled(&mut app, "inner"),
        "what a component builds itself is not written in the Field"
    );
    assert!(
        !disabled(&mut app, "button"),
        "a Button is no form control (form-controls.ts)"
    );
    off.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    assert!(!disabled(&mut app, "direct") && disabled(&mut app, "own"));
}

#[test]
fn a_duplicate_id_elsewhere_gets_an_id_of_its_own() {
    let mut app = Headless::new(
        || view! { <Column><Text id="twice">"a"</Text><Text id="twice">"b"</Text></Column> },
        None,
    );
    assert_eq!(app.id_at(&[0, 0]).unwrap(), "twice");
    assert_ne!(app.id_at(&[0, 1]).unwrap(), "twice");
    assert_eq!(app.node("twice").unwrap().text, "a");
}

#[test]
fn a_select_opens_its_list_and_chooses_an_option() {
    let mut app = Headless::new(
        || {
            let fruit = signal(String::from("a"));
            view! {
                <Select id="fruit" value={move || fruit.get()} onValueChange={move |next: String| fruit.set(next)}
                    options={[{ value: "a", label: "Apple" }, { value: "b", label: "Banana" }]} />
            }
        },
        None,
    );
    let trigger = |app: &mut Headless| app.document()["root"]["children"][0]["children"][0].clone();
    assert_eq!(trigger(&mut app)["id"], json!("fruit-trigger"));
    assert_eq!(trigger(&mut app)["children"][0]["text"], json!("Apple"));
    assert_eq!(
        trigger(&mut app)["children"].as_array().unwrap().len(),
        2,
        "closed: no list"
    );
    app.fire(&[0, 0], "onClick", &[]).unwrap();
    assert_eq!(trigger(&mut app)["children"][2]["id"], json!("fruit-popup"));
    app.fire(&[0, 0, 2, 0, 1], "onClick", &[]).unwrap();
    assert_eq!(trigger(&mut app)["children"][0]["text"], json!("Banana"));
    assert_eq!(
        trigger(&mut app)["children"].as_array().unwrap().len(),
        2,
        "choosing closes it"
    );
    app.fire(&[0, 0], "onKeyDown", &[json!("ArrowUp")]).unwrap();
    assert_eq!(trigger(&mut app)["children"][0]["text"], json!("Apple"));
}

#[test]
fn a_virtual_list_mounts_the_rows_in_view() {
    let offset = slot::<f64>();
    let handed = offset.clone();
    let mut app = Headless::new(
        move || {
            let at = signal(0.0);
            handed.set(Some(at));
            view! {
                <VirtualList items={(0..100).collect::<Vec<i32>>()} itemHeight={20} height={100} overscan={1}
                    offset={move || at.get()} onScroll={move |next: f64, _, _| at.set(next)}
                    renderItem={|item: i32, _| view! { <Text>{item}</Text> }} />
            }
        },
        None,
    );
    let content = |app: &mut Headless| {
        app.document()["root"]["children"][0]["children"][0]["children"].clone()
    };
    assert_eq!(
        content(&mut app).as_array().unwrap().len(),
        7,
        "rows 0 to 5 and the spacer after them"
    );
    let row = app.id_at(&[0, 0, 1]).unwrap();
    offset.get().unwrap().set(40.0);
    app.advance(Duration::ZERO);
    assert_eq!(
        app.id_at(&[0, 0, 1]).unwrap(),
        row,
        "row 1 stays the same node"
    );
    offset.get().unwrap().set(400.0);
    app.advance(Duration::ZERO);
    let rows = content(&mut app);
    assert_eq!(
        rows.as_array().unwrap().len(),
        9,
        "a spacer, rows 19 to 25, a spacer"
    );
    assert_eq!(rows[1]["children"][0]["text"], json!("19"));
}

#[test]
fn a_windowed_virtual_list_mounts_its_window_between_spacers() {
    let start = slot::<f64>();
    let handed = start.clone();
    let mut app = Headless::new(
        move || {
            let from = signal(100.0);
            handed.set(Some(from));
            view! {
                <VirtualList id="feed" itemCount={1000} windowStart={move || from.get()} estimatedItemHeight={20} height={100}
                    offset={2000} items={move || { let from = from.get() as i32; (from..from + 10).collect::<Vec<i32>>() }}
                    keyForItem={|item: &i32, _| *item} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} />
            }
        },
        None,
    );
    let content = |app: &mut Headless| {
        app.document()["root"]["children"][0]["children"][0]["children"].clone()
    };
    let rows = content(&mut app);
    assert_eq!(
        rows.as_array().unwrap().len(),
        12,
        "a spacer, the 10 items, a spacer"
    );
    assert_eq!(rows[0]["style"]["height"].as_f64(), Some(2000.0));
    assert_eq!(rows[11]["style"]["height"].as_f64(), Some(17800.0));
    assert_eq!(rows[1]["children"][0]["text"], json!("100"));
    let layout = app
        .node("feed")
        .unwrap()
        .extra()
        .virtual_list
        .clone()
        .unwrap();
    assert_eq!(
        (layout.item_count, layout.window_start, layout.window_end),
        (1000, 100, 110)
    );
    assert_eq!(layout.rendered_keys.len(), 10);
    // A measured row changes the spacers once it is out of the window.
    let key = layout.rendered_keys[0].clone();
    app.send(
        Event::VirtualListLayout(tarve_native::host::VirtualListRows {
            id: "feed".into(),
            items: vec![tarve_native::host::RowHeight { height: 50.0, key }],
        }),
        false,
    );
    start.get().unwrap().set(200.0);
    app.advance(Duration::ZERO);
    let rows = content(&mut app);
    assert_eq!(
        rows[0]["style"]["height"].as_f64(),
        Some(4030.0),
        "200 estimated rows, one of them measured 30 px taller"
    );
    assert_eq!(rows[1]["children"][0]["text"], json!("200"));
}

#[test]
fn a_timeout_runs_when_the_clock_reaches_it() {
    let fired = Rc::new(Cell::new(0));
    let seen = fired.clone();
    let mut app = Headless::new(
        move || {
            set_timeout(Duration::from_millis(100), move || seen.set(seen.get() + 1));
            view! { <Text>"waiting"</Text> }
        },
        None,
    );
    app.advance(Duration::from_millis(99));
    assert_eq!(fired.get(), 0);
    app.advance(Duration::from_millis(1));
    assert_eq!(fired.get(), 1);
    app.advance(Duration::from_millis(500));
    assert_eq!(fired.get(), 1, "once");
}

#[test]
fn an_otp_slot_rings_its_plain_focus_too() {
    let mut app = Headless::new(
        || {
            let slot = || {
                let mut control = crate::elements::ControlProps::new("otpSlot");
                control.group = "g".into();
                control
            };
            let own = Style::new().with(
                StyleKey::Focus,
                Style::new().with(StyleKey::BorderColor, "#ff0000"),
            );
            view! {
                <View>
                    <View id="otp" control={slot()} />
                    <View id="own" control={slot()} style={own} />
                    <View id="box" />
                </View>
            }
        },
        None,
    );
    let otp = app.node("otp").unwrap().style.to_json();
    let ring = otp.get("focusVisible").cloned().unwrap_or(Value::Null);
    assert!(ring.get("outlineWidth").is_some(), "{otp:?}");
    assert_eq!(
        otp.get("focus"),
        Some(&ring),
        "pointer focus shows the ring"
    );
    let own = app.node("own").unwrap().style.to_json();
    let (focus, visible) = (own.get("focus").unwrap(), own.get("focusVisible").unwrap());
    assert!(
        focus.get("borderColor").is_some() && visible.get("borderColor").is_none(),
        "{own:?}"
    );
    assert_eq!(focus.get("outlineWidth"), visible.get("outlineWidth"));
    let plain = app.node("box").unwrap().style.to_json();
    assert!(
        plain.get("focus").is_none() && plain.get("focusVisible").is_none(),
        "{plain:?}"
    );
}

fn rich_area(weight: Signal<i32>, tail: Signal<String>) -> Node {
    crate::props::create(crate::elements::textarea, move |p| {
        p.id("ta").value("ab cd").rich_text(view! {
            <span style={move || Style::new().with(StyleKey::FontWeight, weight.get())}>"ab"</span>{move || tail.get()}
        })
    })
}

#[test]
fn texts_and_rich_text_areas_follow_their_runs() {
    follows(700, 400, |weight| {
        view! {
            <Text id="t">"a "<span style={move || Style::new().with(StyleKey::FontWeight, weight.get())}>"b"</span></Text>
        }
    });
    follows(true, false, |strong| {
        view! {
            <Text id="t">"a "{move || if strong.get() { view! { <strong>"b"</strong> } } else { view! { <em>"b"</em> } }}</Text>
        }
    });
    follows(700, 400, |weight| {
        rich_area(weight, signal(" cd".to_string()))
    });
    follows(400, 700, |weight| {
        rich_area(weight, signal(" cd".to_string()))
    });
    follows(" cd".to_string(), " c".to_string(), |tail| {
        rich_area(signal(700), tail)
    });

    let mut app = Headless::new(|| rich_area(signal(700), signal(" cd".to_string())), None);
    let area = app.node("ta").unwrap();
    assert!(area.children.is_empty(), "rich text is runs, not nodes");
    assert!(
        area.extra()
            .runs
            .as_ref()
            .is_some_and(|runs| !runs.is_empty()),
        "{:?}",
        area.extra().runs
    );
    drop(app);
    let mut plain = Headless::new(
        || {
            crate::props::create(crate::elements::textarea, |p| {
                p.id("ta").value("ab").rich_text("ab")
            })
        },
        None,
    );
    assert!(
        plain.node("ta").unwrap().extra().runs.is_none(),
        "plain rich text has no runs"
    );
}

thread_local! {
    static CLICKS_RUNS: Cell<usize> = const { Cell::new(0) };
}

/// A pressable counting its clicks.
fn Clicks() -> impl View {
    CLICKS_RUNS.with(|runs| runs.set(runs.get() + 1));
    let clicks = signal(0);
    view! { <Pressable onClick={move |_| clicks.update(|c| *c += 1)}><Text>{move || clicks.get()}</Text></Pressable> }
}

/// A keyed component builds again when its region runs, keeping its signals and its nodes wherever
/// it moved; what a key held goes with its region.
#[test]
fn a_keyed_component_keeps_its_state_and_nodes_when_its_region_runs_again() {
    let (elements, reactive) = (dom::with(|dom| dom.len()), live_nodes());
    let items = slot::<Vec<&'static str>>();
    let shared = items.clone();
    let mut app = Headless::new(
        move || {
            let list = signal(vec!["a", "b"]);
            shared.set(Some(list));
            view! { <Column>{move || list.get().into_iter().map(|label| view! { <Row key={label} id={format!("row-{label}")}><Clicks /></Row> }).collect::<Vec<_>>()}</Column> }
        },
        None,
    );
    let pressable = app.id_at(&[0, 0, 0]).unwrap();
    app.send(Event::Click(Click::of(pressable.clone())), true);
    items.get().unwrap().set(vec!["b", "a", "c"]);
    app.advance(Duration::ZERO);
    assert_eq!(CLICKS_RUNS.with(Cell::get), 5, "each component runs again");
    let order: Vec<String> = (0..3).map(|at| app.id_at(&[0, at]).unwrap()).collect();
    assert_eq!(order, ["row-b", "row-a", "row-c"]);
    assert_eq!(
        app.id_at(&[0, 1, 0]).as_deref(),
        Some(pressable.as_str()),
        "its node moved with it"
    );
    assert_eq!(
        app.node(&pressable).unwrap().children[0].text,
        "1",
        "it keeps its state"
    );
    items.get().unwrap().set(vec!["c"]);
    app.advance(Duration::ZERO);
    assert!(app.node("row-a").is_none() && app.node("row-c").is_some());
    drop(app);
    assert_eq!(
        (dom::with(|dom| dom.len()), live_nodes()),
        (elements, reactive),
        "nothing stays"
    );
}

#[test]
fn a_reactive_id_follows_its_signal() {
    follows(
        String::from("one"),
        String::from("two"),
        |id| view! { <Column><Row id={move || id.get()}><Text>"x"</Text></Row></Column> },
    );
    follows(
        String::from("one"),
        String::from("two"),
        |id| view! { <Select id={move || id.get()} options={[{ value: "a", label: "Apple" }]} /> },
    );
    follows(
        String::from("one"),
        String::from("two"),
        |id| view! { <Modal id={move || id.get()} open={true} title="t">"body"</Modal> },
    );
    follows(String::from("g1"), String::from("g2"), |id| {
        view! {
            <Column>
                <View id={move || id.get()} control={crate::elements::ControlProps::new("radiogroup")}>
                    <View id="r" control={crate::elements::ControlProps::new("radio")} />
                </View>
            </Column>
        }
    });
    follows(false, true, |swap| {
        view! {
            <Column>
                <Row id={move || if swap.get() { "b" } else { "a" }.to_string()}><Text>"1"</Text></Row>
                <Row id={move || if swap.get() { "a" } else { "b" }.to_string()}><Text>"2"</Text></Row>
            </Column>
        }
    });

    let (name, pressed) = (slot::<String>(), Rc::new(Cell::new(0)));
    let (shared, seen) = (name.clone(), pressed.clone());
    let mut app = Headless::new(
        move || {
            let id = signal(String::from("a"));
            shared.set(Some(id));
            let seen = seen.clone();
            view! { <Column><Pressable id={move || id.get()} onClick={move |_| seen.set(seen.get() + 1)}><Text>"press"</Text></Pressable></Column> }
        },
        None,
    );
    name.get().unwrap().set(String::from("b"));
    app.advance(Duration::ZERO);
    assert!(app.node("a").is_none() && app.node("b").is_some());
    app.send(Event::Click(Click::of("b")), true);
    assert_eq!(pressed.get(), 1, "events find the element by its new id");
    assert_eq!(dom::with(|dom| dom.key_of("a")), None);
}

#[test]
fn a_closure_child_swapping_kinds_under_one_id_keeps_the_id() {
    follows(false, true, |row| {
        view! {
            <Column>{move || if row.get() { view! { <Row id="same"><Text>"two"</Text></Row> } } else { view! { <Text id="same">"one"</Text> } }}</Column>
        }
    });
}

#[test]
fn a_prop_its_kind_reads_changes_the_native_kind() {
    let orientation = slot::<String>();
    let shared = orientation.clone();
    let mut app = Headless::new(
        move || {
            let value = signal(String::from("horizontal"));
            shared.set(Some(value));
            view! { <ButtonGroup id="g" orientation={move || value.get()}><Button id="a">"a"</Button><Button>"b"</Button></ButtonGroup> }
        },
        None,
    );
    assert_eq!(app.node("g").unwrap().kind_name(), "row");
    let pressed = dom::with(|dom| dom.key_of("a"));
    orientation.get().unwrap().set(String::from("vertical"));
    app.advance(Duration::ZERO);
    let group = app.node("g").unwrap();
    assert_eq!(group.kind_name(), "column", "the node is a column now");
    assert_eq!(group.children.len(), 2, "with its children");
    assert_eq!(
        dom::with(|dom| dom.key_of("a")),
        pressed,
        "the same elements"
    );
    orientation.get().unwrap().set(String::from("horizontal"));
    app.advance(Duration::ZERO);
    assert_eq!(app.node("g").unwrap().kind_name(), "row");
}

#[test]
fn a_select_keeps_what_its_class_writes_as_the_class_changes() {
    follows(
        String::from("bg-red-500"),
        String::from("bg-blue-500"),
        |class| {
            view! {
                <Select class={move || class.get()} options={[{ value: "a", label: "Apple" }]} />
            }
        },
    );
}

/// A prop bound to `Prop::maybe`: left out, then given, then left out, each like a fresh render
/// without it or with it.
fn left_out(
    render: impl Fn(Signal<bool>) -> Node + 'static,
    without: fn() -> Node,
    with: fn() -> Node,
) {
    let on = slot::<bool>();
    let shared = on.clone();
    let mut app = Headless::new(
        move || {
            let given = signal(false);
            shared.set(Some(given));
            render(given)
        },
        None,
    );
    let mut shows = Vec::new();
    for given in [false, true, false] {
        on.get().unwrap().set(given);
        app.advance(Duration::ZERO);
        shows.push(shown(&mut app));
    }
    drop(app);
    for (at, given) in [false, true, false].into_iter().enumerate() {
        let mut fresh = Headless::new(if given { with } else { without }, None);
        let want = shown(&mut fresh);
        assert!(
            shows[at] == want,
            "phase {at} (given: {given}): {}",
            difference(&want, &shows[at], String::from("document"))
        );
    }
}

#[test]
fn a_prop_left_out_is_as_if_not_given() {
    left_out(
        |on| view! { <Column id="c" gap={Prop::maybe(move || on.get().then_some(18.0))}><Text>"a"</Text><Text>"b"</Text></Column> },
        || view! { <Column id="c"><Text>"a"</Text><Text>"b"</Text></Column> },
        || view! { <Column id="c" gap={18}><Text>"a"</Text><Text>"b"</Text></Column> },
    );
    left_out(
        |on| view! { <Button id="b" disabled={Prop::maybe(move || on.get().then_some(true))}>"go"</Button> },
        || view! { <Button id="b">"go"</Button> },
        || view! { <Button id="b" disabled={true}>"go"</Button> },
    );
    left_out(
        |on| view! { <Column><Row id={Prop::maybe(move || on.get().then(|| String::from("r")))}><Text>"x"</Text></Row></Column> },
        || view! { <Column><Row><Text>"x"</Text></Row></Column> },
        || view! { <Column><Row id="r"><Text>"x"</Text></Row></Column> },
    );
}

#[test]
fn a_composite_reads_a_prop_left_out_as_its_default_or_none() {
    let on = Rc::new(Cell::new(false));
    let width = {
        let on = on.clone();
        Prop::given_or(Some(Prop::maybe(move || on.get().then_some(18.0))), 248.0)
    };
    let value = {
        let on = on.clone();
        Prop::given(Some(Prop::maybe(move || {
            on.get().then(|| String::from("a"))
        })))
    };
    assert_eq!((width.get(), value.get()), (248.0, None));
    on.set(true);
    assert_eq!((width.get(), value.get()), (18.0, Some(String::from("a"))));
    assert_eq!(
        (
            Prop::given_or(None, 248.0).get(),
            Prop::given_or(Some(Prop::Static(4.0)), 248.0).get()
        ),
        (248.0, 4.0)
    );
    assert_eq!(
        (
            Prop::<f64>::given(None).get(),
            Prop::given(Some(Prop::Static(4.0))).get()
        ),
        (None, Some(4.0))
    );
}

/// An expansion takes its element's id as given: a reactive one follows its signal on what it
/// builds, and the element keeps none.
#[test]
fn an_expansion_takes_its_elements_id_as_given() {
    let held = slot::<String>();
    let shared = held.clone();
    let mut app = Headless::new(
        move || {
            let name = signal(String::from("a"));
            shared.set(Some(name));
            let reactive = view! { <div id={move || name.get()}>"x"</div> };
            let fixed = view! { <div id="f">"z"</div> };
            let (reactive_id, fixed_id) = (
                dom::take_id(reactive.keys()[0]),
                dom::take_id(fixed.keys()[0]),
            );
            let none = view! { <div>"n"</div> };
            assert!(dom::take_id(none.keys()[0]).is_none());
            view! { <Column><Row id={reactive_id.unwrap()}>"y"</Row>{reactive}<Row id={fixed_id.unwrap()}>"w"</Row>{fixed}{none}</Column> }
        },
        None,
    );
    let ids = |app: &mut Headless| {
        (0..4)
            .map(|at| app.id_at(&[0, at]).unwrap())
            .collect::<Vec<_>>()
    };
    let before = ids(&mut app);
    assert_eq!((before[0].as_str(), before[2].as_str()), ("a", "f"));
    assert!(
        before[1] != "a" && before[3] != "f",
        "the elements keep no id: {before:?}"
    );
    held.get().unwrap().set(String::from("b"));
    app.advance(Duration::ZERO);
    let after = ids(&mut app);
    assert_eq!(
        (after[0].as_str(), after[1].as_str(), after[2].as_str()),
        ("b", before[1].as_str(), "f")
    );
}

#[component]
fn Labelled(label: Prop<String>) -> impl View {
    view! { <Text>{move || label.get_or(String::from("none"))}</Text> }
}

#[component]
fn Chosen(choice: Prop<Option<String>>) -> impl View {
    view! { <Text>{move || choice.get().unwrap_or_else(|| String::from("none"))}</Text> }
}

/// An `Option` given for a prop, from a closure or plain, leaves it out on `None` as `Prop::maybe`
/// does: element attributes, style keys, component props and an app's component's. A prop whose
/// type is an `Option` keeps its own `None`.
#[test]
fn an_option_given_for_a_prop_leaves_it_out_on_none() {
    left_out(
        |on| view! { <Column id="c" gap={move || on.get().then_some(18)} padding={move || on.get().then_some(8)}><Text>"a"</Text><Text>"b"</Text></Column> },
        || view! { <Column id="c"><Text>"a"</Text><Text>"b"</Text></Column> },
        || view! { <Column id="c" gap={18} padding={8}><Text>"a"</Text><Text>"b"</Text></Column> },
    );
    left_out(
        |on| view! { <Button id="b" variant={move || on.get().then_some("secondary")} disabled={move || on.get().then_some(true)}>"go"</Button> },
        || view! { <Button id="b">"go"</Button> },
        || view! { <Button id="b" variant="secondary" disabled={true}>"go"</Button> },
    );
    left_out(
        |on| view! { <Column><Row id={move || on.get().then_some("r")}><Text>"x"</Text></Row></Column> },
        || view! { <Column><Row><Text>"x"</Text></Row></Column> },
        || view! { <Column><Row id="r"><Text>"x"</Text></Row></Column> },
    );
    left_out(
        |on| view! { <a href="/" ariaLabel={move || on.get().then_some("named")}>"x"</a> },
        || view! { <a href="/">"x"</a> },
        || view! { <a href="/" ariaLabel="named">"x"</a> },
    );
    left_out(
        |on| view! { <div class={move || on.get().then_some("p-4")}>"x"</div> },
        || view! { <div>"x"</div> },
        || view! { <div class="p-4">"x"</div> },
    );
    left_out(
        |on| view! { <div style={crate::__private::style! { width: move || on.get().then_some(40) }}>"x"</div> },
        || view! { <div>"x"</div> },
        || view! { <div style={crate::__private::style! { width: 40 }}>"x"</div> },
    );
    left_out(
        |on| view! { <Labelled label={move || on.get().then_some("x")} /> },
        || view! { <Labelled label="none" /> },
        || view! { <Labelled label="x" /> },
    );
    left_out(
        |on| view! { <Chosen choice={move || on.get().then(|| String::from("x"))} /> },
        || view! { <Chosen choice={None} /> },
        || view! { <Chosen choice={Some(String::from("x"))} /> },
    );
    left_out(
        |_| view! { <Chosen choice={move || None} /> },
        || view! { <Chosen choice={None} /> },
        || view! { <Chosen choice={None} /> },
    );
    // A fixed `None` is not written: no effect either.
    for given in [false, true] {
        let mut plain = Headless::new(
            move || {
                view! {
                    <Column>
                        <Button id="b" variant={given.then_some("secondary")} glass={given.then_some(true)}>"go"</Button>
                        <Text size={given.then_some(18)}>"t"</Text>
                        <a href="/" ariaLabel={given.then_some("named")} class={given.then_some("p-4")}>"x"</a>
                        <Labelled label={given.then_some("x")} />
                    </Column>
                }
            },
            None,
        );
        let got = (shown(&mut plain), live_nodes());
        drop(plain);
        let render: fn() -> Node = if given {
            || view! { <Column><Button id="b" variant="secondary" glass={true}>"go"</Button><Text size={18}>"t"</Text><a href="/" ariaLabel="named" class="p-4">"x"</a><Labelled label="x" /></Column> }
        } else {
            || view! { <Column><Button id="b">"go"</Button><Text>"t"</Text><a href="/">"x"</a><Labelled label="none" /></Column> }
        };
        let mut fresh = Headless::new(render, None);
        let want = (shown(&mut fresh), live_nodes());
        assert!(
            got.0 == want.0,
            "given: {given}: {}",
            difference(&want.0, &got.0, String::from("document"))
        );
        assert_eq!(got.1, want.1, "given: {given}: reactive nodes");
    }
}

#[component]
fn Stepper(#[prop(default = 3)] step: Prop<i32>) -> impl View {
    view! { <Text id="step">{move || step.get()}</Text> }
}

/// An app's own type: `#[derive(Prop)]` makes an `Option` of it leave the prop out, a plain read
/// giving its `Default`.
#[derive(Clone, Debug, Default, PartialEq, tarve_macros::Prop)]
struct Level(u8);

#[component]
fn Meter(level: Prop<Level>) -> impl View {
    view! { <Text id="level">{move || level.get().0}</Text> }
}

/// A component's prop left out, by a fixed `None` (not written: no binding) or by a reactive one
/// reading `None`, shows its `#[prop(default)]` as one not given; Show's `when` and For's `each`
/// left out are falsy and empty.
#[test]
fn a_prop_left_out_takes_its_default() {
    let step = |app: &mut Headless| app.node("step").map(|node| node.text);
    let mut plain = Headless::new(|| view! { <Stepper/> }, None);
    assert_eq!(step(&mut plain).as_deref(), Some("3"));
    let unwritten = live_nodes();
    drop(plain);
    let mut fixed = Headless::new(|| view! { <Stepper step={None::<i32>}/> }, None);
    assert_eq!(step(&mut fixed).as_deref(), Some("3"));
    assert_eq!(live_nodes(), unwritten, "a fixed `None` binds nothing");
    drop(fixed);
    let mut given = Headless::new(|| view! { <Stepper step={Prop::Static(5)}/> }, None);
    assert_eq!(step(&mut given).as_deref(), Some("5"));
    drop(given);
    let held = slot::<Option<i32>>();
    let shared = held.clone();
    let mut app = Headless::new(
        move || {
            let value = signal(None::<i32>);
            shared.set(Some(value));
            view! { <Stepper step={move || value.get()}/> }
        },
        None,
    );
    assert_eq!(step(&mut app).as_deref(), Some("3"));
    held.get().unwrap().set(Some(7));
    app.advance(Duration::ZERO);
    assert_eq!(step(&mut app).as_deref(), Some("7"));
    held.get().unwrap().set(None);
    app.advance(Duration::ZERO);
    assert_eq!(
        step(&mut app).as_deref(),
        Some("3"),
        "the default again once it is left out"
    );
    drop(app);
    let mut level = Headless::new(|| view! { <Meter level={None::<Level>}/> }, None);
    assert_eq!(
        level.node("level").map(|node| node.text).as_deref(),
        Some("0")
    );
    drop(level);
    let mut shows = Headless::new(
        || view! { <Column><Show when={None::<bool>} fallback={|| view! { <Text id="off">"off"</Text> }}><Text id="on">"on"</Text></Show><For each={None::<Vec<i32>>} key={|n: &i32| *n}>{|n: i32| view! { <Text id="item">{n}</Text> }}</For></Column> },
        None,
    );
    assert!(
        shows.node("off").is_some() && shows.node("on").is_none() && shows.node("item").is_none(),
        "{}",
        shows.document()
    );
}

/// An input whose `type` changes is built as a fresh render builds it, the ids it names its
/// expansion's parts by too.
#[test]
fn an_input_changing_type_names_its_parts_as_a_fresh_render() {
    follows(
        String::from("password"),
        String::from("radio"),
        |kind| view! { <Column><input type={move || kind.get()} /></Column> },
    );
    follows(
        String::from("password"),
        String::from("radio"),
        |kind| view! { <Column><input id="i" type={move || kind.get()} /></Column> },
    );
}

/// `position: static` is CSS's initial flow: the same as writing no position and no offsets.
#[test]
fn a_static_position_is_the_initial_one() {
    // One app at a time (a live one keeps its ids), under windows of ids of their own.
    let written = Headless::new(|| view! { <Column id="c"><View id="v" style={{ position: "static", top: 10, width: 4, hover: { left: 2 } }} /></Column> }, None).document()["root"]["children"].take();
    let plain = Headless::new(
        || view! { <Column id="c"><View id="v" style={{ width: 4 }} /></Column> },
        None,
    )
    .document()["root"]["children"]
        .take();
    assert_eq!(written, plain);
}

/// `style!`'s arms for the host keys markup refuses say what `tarve_style::host::MARKUP_REFUSALS`
/// says.
#[test]
fn style_refuses_what_the_host_table_refuses() {
    let source = include_str!("lib.rs").replace("\r\n", "\n");
    for (key, why) in tarve_style::host::MARKUP_REFUSALS {
        let name = key.name();
        let arm = format!(
            "    (@key {name}) => {{\n        ::core::compile_error!(\"`{name}`: {}\")\n    }};\n",
            why.replace('"', "\\\"")
        );
        assert!(source.contains(&arm), "no `style!` arm for `{name}`: {arm}");
    }
}

/// A node set names a node as its node does.
#[test]
fn a_shared_native_id_is_the_native_id() {
    for (index, generation) in [(0, 0), (7, 1), (10, 9), (123_456, 42), (u32::MAX, u32::MAX)] {
        let key = crate::dom::Key { index, generation };
        assert_eq!(
            &*crate::dom::id::shared_native_id(key),
            crate::dom::id::native_id(key)
        );
    }
}

#[test]
#[ignore]
fn id_cost_on_2000_rows() {
    use std::time::Instant;
    const ROWS: usize = 2000;
    fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    }
    let rows = |named: bool| {
        move || {
            let count = signal(0);
            view! { <Column>{(0..ROWS).map(move |i| if named { view! { <div id={format!("row-{i}")}><Text>{move || count.get() + i}</Text></div> } } else { view! { <div><Text>{move || count.get() + i}</Text></div> } }).collect::<Vec<_>>()}</Column> }
        }
    };
    for named in [false, true] {
        let mut builds = Vec::new();
        let mut nodes = 0;
        for _ in 0..15 {
            let start = Instant::now();
            let mut app = Headless::new(rows(named), None);
            let _ = app.commands();
            builds.push(start.elapsed().as_secs_f64() * 1e6);
            nodes = dom::with(|dom| dom.compiled);
            dom::with(|dom| dom.compiled = 0);
            drop(app);
        }
        println!(
            "named={named} build {:.0} us total, {:.3} us/node ({nodes} nodes compiled)",
            median(builds.clone()),
            median(builds) / nodes as f64
        );
    }
    // The id work alone, per node, as build, patch and an event pay it.
    let keys: Vec<crate::dom::Key> = (0..4000u32)
        .map(|index| crate::dom::Key {
            index,
            generation: 1,
        })
        .collect();
    let mut t = Vec::new();
    for _ in 0..31 {
        let s = Instant::now();
        let ids: Vec<String> = keys.iter().map(|k| crate::dom::id::native_id(*k)).collect();
        std::hint::black_box(&ids);
        drop(ids);
        t.push(s.elapsed().as_secs_f64() * 1e9 / 4000.0);
    }
    println!("build: native_id String {:.1} ns/node", median(t));
    let mut t = Vec::new();
    for _ in 0..31 {
        let s = Instant::now();
        let ids: Vec<std::sync::Arc<str>> = keys
            .iter()
            .map(|k| crate::dom::id::shared_native_id(*k))
            .collect();
        std::hint::black_box(&ids);
        drop(ids);
        t.push(s.elapsed().as_secs_f64() * 1e9 / 4000.0);
    }
    println!("patch: shared_id Arc<str> {:.1} ns/node", median(t));
    let named: Vec<std::sync::Arc<str>> = (0..4000)
        .map(|i| std::sync::Arc::from(format!("row-{i}")))
        .collect();
    let mut t = Vec::new();
    for _ in 0..31 {
        let s = Instant::now();
        let ids: Vec<std::sync::Arc<str>> = named.iter().map(std::sync::Arc::clone).collect();
        std::hint::black_box(&ids);
        drop(ids);
        t.push(s.elapsed().as_secs_f64() * 1e9 / 4000.0);
    }
    println!("patch: shared_id of an app id {:.1} ns/node", median(t));
    let ids: Vec<String> = keys.iter().map(|k| crate::dom::id::native_id(*k)).collect();
    let mut t = Vec::new();
    for _ in 0..31 {
        let s = Instant::now();
        for id in &ids {
            std::hint::black_box(crate::dom::id::key_of(std::hint::black_box(id)));
        }
        t.push(s.elapsed().as_secs_f64() * 1e9 / 4000.0);
    }
    println!("event: key_of parse {:.1} ns/lookup", median(t));
    let map: rustc_hash::FxHashMap<std::rc::Rc<str>, crate::dom::Key> = (0..2000)
        .map(|i| (std::rc::Rc::from(format!("row-{i}")), keys[i]))
        .collect();
    let named_ids: Vec<String> = (0..2000).map(|i| format!("row-{i}")).collect();
    let mut t = Vec::new();
    for _ in 0..31 {
        let s = Instant::now();
        for id in &named_ids {
            std::hint::black_box(map.get(std::hint::black_box(id.as_str())));
        }
        t.push(s.elapsed().as_secs_f64() * 1e9 / 2000.0);
    }
    println!("event: app-id map lookup {:.1} ns/lookup", median(t));
    let native: std::collections::HashMap<Box<str>, u32> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (Box::from(id.as_str()), i as u32))
        .collect();
    let mut t = Vec::new();
    for _ in 0..31 {
        let s = Instant::now();
        for id in &ids {
            std::hint::black_box(native.get(std::hint::black_box(id.as_str())));
        }
        t.push(s.elapsed().as_secs_f64() * 1e9 / 4000.0);
    }
    println!(
        "native: id -> NodeKey std HashMap lookup {:.1} ns/lookup",
        median(t)
    );
    let mut t = Vec::new();
    for _ in 0..31 {
        let s = Instant::now();
        let m: std::collections::HashMap<Box<str>, u32> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (Box::from(id.as_str()), i as u32))
            .collect();
        std::hint::black_box(&m);
        drop(m);
        t.push(s.elapsed().as_secs_f64() * 1e9 / 4000.0);
    }
    println!("native: id index insert+drop {:.1} ns/node", median(t));
    // A patch of every row's text.
    for named in [false, true] {
        let count = slot::<i32>();
        let shared = count.clone();
        let mut app = Headless::new(
            move || {
                let c = signal(0);
                shared.set(Some(c));
                view! { <Column>{(0..ROWS).map(move |i| if named { view! { <div id={format!("row-{i}")}><Text>{move || c.get() + i as i32}</Text></div> } } else { view! { <div><Text>{move || c.get() + i as i32}</Text></div> } }).collect::<Vec<_>>()}</Column> }
            },
            None,
        );
        let _ = app.commands();
        let mut t = Vec::new();
        for n in 1..31 {
            let s = Instant::now();
            count.get().unwrap().set(n);
            app.advance(Duration::ZERO);
            let c = app.commands();
            t.push(s.elapsed().as_secs_f64() * 1e6);
            std::hint::black_box(c);
        }
        println!(
            "named={named} patch all {ROWS} texts {:.0} us, {:.3} us/node",
            median(t.clone()),
            median(t) / ROWS as f64
        );
        drop(app);
    }
    println!(
        "sizes: String {} B, Arc<str> {} B, Key {} B",
        std::mem::size_of::<String>(),
        std::mem::size_of::<std::sync::Arc<str>>(),
        std::mem::size_of::<crate::dom::Key>()
    );
}

#[test]
fn animate_presence_follows_enter_exit_and_id() {
    let from = |opacity: f64| crate::elements::MotionFrom {
        opacity: Some(opacity),
        ..Default::default()
    };
    follows(0.5, 1.0, move |o| {
        view! {
            <AnimatePresence id="a" present={true} exit={{ opacity: 0 }} enter={move || from(o.get())}><View id="v" style={{ opacity: 1 }} /></AnimatePresence>
        }
    });
    follows(0.0, 0.5, move |o| {
        view! {
            <AnimatePresence id="a" present={true} exit={move || from(o.get())}><View id="v" style={{ opacity: 1 }} /></AnimatePresence>
        }
    });
    follows(String::from("a"), String::from("b"), |id| {
        view! {
            <AnimatePresence id={move || id.get()} present={true} exit={{ opacity: 0 }}><View id="v" style={{ opacity: 1 }} /></AnimatePresence>
        }
    });
}

/// The node at `position` (child indices from the root).
fn node_at(app: &mut Headless, position: &[usize]) -> NativeNode {
    let id = app
        .id_at(position)
        .unwrap_or_else(|| panic!("no node at {position:?}"));
    app.node(&id).unwrap()
}

/// The creates and removes of the batches `commands` hold, by id (nested creates aside).
fn structure(commands: &[Command]) -> (Vec<String>, Vec<String>) {
    let (mut created, mut removed) = (Vec::new(), Vec::new());
    for command in commands {
        if let Command::Mutate { mutations } = command {
            let (mut more, mut gone) = created_and_removed(mutations);
            created.append(&mut more);
            removed.append(&mut gone);
        }
    }
    (created, removed)
}

/// The node `id` names in `document`, searched depth first.
fn find<'a>(document: &'a Value, id: &str) -> Option<&'a Value> {
    if document["id"] == id {
        return Some(document);
    }
    document["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|child| find(child, id))
}

/// A region whose run builds its field again keeps the field's native node while text is typed
/// into it: same id, nothing created nor removed, the typed text shown.
#[test]
fn a_rerun_keeps_the_input_typed_into() {
    let mut app = Headless::new(
        move || {
            let value = signal(String::new());
            view! {
                <Column>{move || {
                    let now = value.get();
                    let letters = format!("{} letters", now.len());
                    view! { <Row><Text>{letters}</Text><Input value={now} onChange={move |next: String| value.set(next)} /></Row> }
                }}</Column>
            }
        },
        None,
    );
    let input = app.id_at(&[0, 0, 1]).unwrap();
    for typed in ["a", "ab", "abc"] {
        app.send(
            Event::Change(TextValue {
                id: input.clone(),
                value: typed.into(),
                edits: None,
            }),
            false,
        );
        let commands = app.commands();
        assert_eq!(
            structure(&commands),
            (vec![], vec![]),
            "{typed}: patches only: {commands:?}"
        );
        assert_eq!(app.id_at(&[0, 0, 1]).as_deref(), Some(input.as_str()));
        assert_eq!(
            app.node(&input).unwrap().extra().value.as_deref(),
            Some(typed)
        );
        assert_eq!(
            node_at(&mut app, &[0, 0, 0]).text,
            format!("{} letters", typed.len())
        );
    }
}

/// A button counting its clicks in a signal of its own.
fn Count() -> impl View {
    let count = signal(0);
    view! { <Button onClick={move |_| count.update(|n| *n += 1)}>{move || format!("count {}", count.get())}</Button> }
}

/// A component a region's run builds again at the same place keeps its signals, and the new run's
/// handlers get the events from then on.
#[test]
fn a_component_built_again_at_the_same_place_keeps_its_signals() {
    let label = slot::<&'static str>();
    let shared = label.clone();
    let mut app = Headless::new(
        move || {
            let title = signal("a");
            shared.set(Some(title));
            view! { <Column>{move || {
                let title = title.get();
                view! { <Row><Text>{title}</Text><Count /></Row> }
            }}</Column> }
        },
        None,
    );
    let button = app.id_at(&[0, 0, 1]).unwrap();
    app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
    app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
    let _ = app.commands();
    label.get().unwrap().set("b");
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(structure(&commands), (vec![], vec![]), "{commands:?}");
    assert_eq!(app.id_at(&[0, 0, 1]).as_deref(), Some(button.as_str()));
    let shows = |app: &mut Headless| format!("{:?}", app.node(&button));
    assert!(shows(&mut app).contains("count 2"), "{}", shows(&mut app));
    app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
    assert!(
        shows(&mut app).contains("count 3"),
        "the new run's handler counts on: {}",
        shows(&mut app)
    );
}

/// Another component in the place, or another key, starts fresh; so does a branch shown again.
#[test]
fn a_swapped_branch_or_key_starts_fresh() {
    let which = slot::<u8>();
    let shared = which.clone();
    let mut app = Headless::new(
        move || {
            let branch = signal(0u8);
            shared.set(Some(branch));
            view! { <Column>{move || match branch.get() {
                0 => view! { <Count key={0} /> }.into_node(),
                1 => view! { <Count key={1} /> }.into_node(),
                _ => view! { <Text>"none"</Text> }.into_node(),
            }}</Column> }
        },
        None,
    );
    app.fire(&[0, 0], "onClick", &[]).unwrap();
    let shows = |app: &mut Headless| format!("{:?}", node_at(app, &[0, 0]));
    assert!(shows(&mut app).contains("count 1"));
    let first = app.id_at(&[0, 0]).unwrap();
    which.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    assert_ne!(
        app.id_at(&[0, 0]).unwrap(),
        first,
        "another key: another node"
    );
    assert!(
        shows(&mut app).contains("count 0"),
        "another key: fresh signals"
    );
    which.get().unwrap().set(2);
    app.advance(Duration::ZERO);
    which.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    assert!(
        shows(&mut app).contains("count 0"),
        "a branch shown again starts fresh"
    );
}

/// Signals a region's closure makes outside any component start fresh at each run (Solid's rule).
#[test]
fn signals_made_in_a_regions_closure_start_fresh() {
    let made = Rc::new(Cell::new(0));
    let seen = made.clone();
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                runs.get();
                let local = signal(0);
                seen.set(seen.get() + 1);
                local.update(|n| *n += 1);
                view! { <Text>{move || local.get()}</Text> }
            }}</Column> }
        },
        None,
    );
    for run in 1..=3 {
        tick.get().unwrap().set(run);
        app.advance(Duration::ZERO);
        assert_eq!(node_at(&mut app, &[0, 0]).text, "1", "run {run}: fresh");
    }
    assert_eq!(made.get(), 4);
}

/// The focused field keeps focus over a rerun (its node stays, so native's focus does), and an
/// event native sent for its id before the rerun's commit reached it goes to the new run's handler.
#[test]
fn an_event_queued_before_a_rerun_reaches_the_new_run() {
    let got = Rc::new(std::cell::RefCell::new(Vec::<(u32, String)>::new()));
    let log = got.clone();
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            let log = log.clone();
            view! { <Column>{move || {
                let run = runs.get();
                let log = log.clone();
                view! { <Input id="field" onChange={move |next: String| log.borrow_mut().push((run, next))} /> }
            }}</Column> }
        },
        None,
    );
    app.send(
        Event::Focus(tarve_native::host::Target::new("field")),
        false,
    );
    tick.get().unwrap().set(1);
    app.send_many([Event::Change(TextValue {
        id: "field".into(),
        value: "a".into(),
        edits: None,
    })]);
    assert_eq!(got.borrow().as_slice(), &[(1, "a".to_string())]);
    tick.get().unwrap().set(2);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(structure(&commands), (vec![], vec![]), "{commands:?}");
    app.send(
        Event::Change(TextValue {
            id: "field".into(),
            value: "ab".into(),
            edits: None,
        }),
        false,
    );
    assert_eq!(got.borrow().last(), Some(&(2, "ab".to_string())));
    assert!(app.node("field").is_some());
}

/// An explicit id goes to the new run's element while both runs are alive, also when it moved to
/// another place in the run: no generated id, nothing waiting.
#[test]
fn an_explicit_id_goes_to_the_new_run_where_it_moved() {
    let flip = slot::<bool>();
    let shared = flip.clone();
    let mut app = Headless::new(
        move || {
            let moved = signal(false);
            shared.set(Some(moved));
            view! { <Column>{move || if moved.get() {
                view! { <Row><Text>"before"</Text><Column><Input id="name" /></Column></Row> }.into_node()
            } else {
                view! { <Row><Input id="name" /><Text>"after"</Text></Row> }.into_node()
            }}</Column> }
        },
        None,
    );
    for now in [true, false, true] {
        flip.get().unwrap().set(now);
        app.advance(Duration::ZERO);
        let commands = app.commands();
        let (created, removed) = structure(&commands);
        assert!(
            !created.contains(&"name".to_string()) && !removed.contains(&"name".to_string()),
            "{now}: {commands:?}"
        );
        assert!(app.node("name").is_some());
        assert!(dom::with(|dom| dom.waiting.is_empty()), "{now}");
        assert_eq!(
            dom::with(|dom| dom.key_of("name").map(|key| dom.native_id(key))).as_deref(),
            Some("name")
        );
    }
}

/// A written child that shows nothing this time holds its place: the ones after it take over the
/// same ones as before (not the one that went); keyed children pair by key wherever they are.
#[test]
fn an_empty_child_holds_its_place_and_keys_pair_by_key() {
    let state = slot::<(bool, Vec<u32>)>();
    let shared = state.clone();
    let mut app = Headless::new(
        move || {
            let now = signal((true, vec![1, 2, 3]));
            shared.set(Some(now));
            view! { <Column>{move || {
                let (head, keys) = now.get();
                view! { <Row>
                    {head.then(|| view! { <Input value="head" /> })}
                    <Input value="a" />
                    <Input value="b" />
                    {keys.into_iter().map(|key| view! { <Input key={key} value={key.to_string()} /> }).collect::<Vec<_>>()}
                </Row> }
            }}</Column> }
        },
        None,
    );
    let ids = |app: &mut Headless, from: usize, count: usize| {
        (from..from + count)
            .map(|at| app.id_at(&[0, 0, at]).unwrap())
            .collect::<Vec<_>>()
    };
    let before = ids(&mut app, 0, 6);
    state.get().unwrap().set((false, vec![3, 1, 2]));
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(
        structure(&commands),
        (vec![], vec![before[0].clone()]),
        "{commands:?}"
    );
    assert_eq!(
        ids(&mut app, 0, 5),
        [&before[1], &before[2], &before[5], &before[3], &before[4]].map(Clone::clone)
    );
    let value = |app: &mut Headless, at: usize| node_at(app, &[0, 0, at]).extra().value.clone();
    assert_eq!(value(&mut app, 0).as_deref(), Some("a"));
    assert_eq!(value(&mut app, 2).as_deref(), Some("3"));
}

/// What a run registers by name stays registered once the last run's cleanups ran: a label still
/// names its control, a ref holds the new element, an uncontrolled radio group and checkbox keep
/// their choice.
#[test]
fn registrations_by_name_survive_a_rerun() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let node = Rc::new(Cell::new(None));
    let handed = node.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            let held = create_ref();
            handed.set(Some(held));
            view! { <Column>{move || {
                runs.get();
                view! { <Column>
                    <label htmlFor="mail">"Mail"</label>
                    <input id="mail" ref={held} />
                    <input id="cb" type="checkbox" label="Keep" defaultChecked={false} />
                    <Column>
                        <input id="ra" type="radio" name="g" value="a" label="A" defaultChecked />
                        <input id="rb" type="radio" name="g" value="b" label="B" />
                    </Column>
                </Column> }
            }}</Column> }
        },
        None,
    );
    // The node holding `id`'s checked state: it, or the first under it that has one.
    fn control(node: &Value) -> Option<&Value> {
        if !node["control"]["checked"].is_null() {
            return Some(node);
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(control)
    }
    let checked = |app: &mut Headless, id: &str| {
        let document = app.document();
        control(find(&document["root"], id).unwrap_or_else(|| panic!("{id}")))
            .unwrap_or_else(|| panic!("{id}: no control"))["control"]["checked"]
            .clone()
    };
    let control = |app: &mut Headless, id: &str| {
        let document = app.document();
        control(find(&document["root"], id).unwrap_or_else(|| panic!("{id}")))
            .unwrap_or_else(|| panic!("{id}: no control"))["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let labelled = app.node("mail").unwrap().extra().labelled_by.clone();
    assert!(!labelled.is_empty());
    let (cb, rb) = (control(&mut app, "cb"), control(&mut app, "rb"));
    app.send(Event::Click(Click::of(cb)), false);
    app.send(Event::Click(Click::of(rb)), false);
    assert_eq!(
        (
            checked(&mut app, "cb"),
            checked(&mut app, "ra"),
            checked(&mut app, "rb")
        ),
        (json!(true), json!(false), json!(true))
    );
    for run in 1..3 {
        tick.get().unwrap().set(run);
        app.advance(Duration::ZERO);
        let commands = app.commands();
        assert_eq!(structure(&commands), (vec![], vec![]), "{commands:?}");
        assert_eq!(
            app.node("mail").unwrap().extra().labelled_by,
            labelled,
            "run {run}"
        );
        assert_eq!(
            node.get()
                .unwrap()
                .get_untracked()
                .and_then(|handle| handle.id())
                .as_deref(),
            Some("mail"),
            "run {run}"
        );
        assert_eq!(
            (
                checked(&mut app, "cb"),
                checked(&mut app, "ra"),
                checked(&mut app, "rb")
            ),
            (json!(true), json!(false), json!(true)),
            "run {run}"
        );
    }
}

/// An uncontrolled field (a fixed default) keeps what was typed in it over a rerun.
#[test]
fn an_uncontrolled_field_keeps_its_text_over_a_rerun() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Row><Text>{run}</Text><input id="free" defaultValue="start" /></Row> }
            }}</Column> }
        },
        None,
    );
    app.send(
        Event::Change(TextValue {
            id: "free".into(),
            value: "typed".into(),
            edits: None,
        }),
        false,
    );
    let _ = app.commands();
    let held = |key| {
        dom::with(|dom| {
            dom.get(key)
                .and_then(|el| el.compiled.as_ref())
                .and_then(|compiled| compiled.value().cloned())
        })
    };
    let before = dom::with(|dom| dom.key_of("free")).unwrap();
    assert_eq!(
        held(before).as_deref(),
        Some("typed"),
        "native shows what was typed"
    );
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(structure(&commands), (vec![], vec![]), "{commands:?}");
    assert!(
        !format!("{commands:?}").contains("start"),
        "nothing puts the default back: {commands:?}"
    );
    let after = dom::with(|dom| dom.key_of("free")).unwrap();
    assert_ne!(after, before, "built again");
    assert_eq!(held(after).as_deref(), Some("typed"));
}

/// Keyed rows reordered while one of them changes: each keeps its node, the changed one is patched.
#[test]
fn rows_reordered_and_changed_together_keep_their_nodes() {
    let rows = slot::<Vec<(u32, &'static str)>>();
    let shared = rows.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(vec![(1, "a"), (2, "b"), (3, "c")]);
            shared.set(Some(now));
            view! { <Column>{move || now.get().into_iter().map(|(id, label)| view! { <Row key={id}><Text>{label}</Text><Input value={label} /></Row> }).collect::<Vec<_>>()}</Column> }
        },
        None,
    );
    let before: Vec<String> = (0..3).map(|at| app.id_at(&[0, at]).unwrap()).collect();
    let field = app.id_at(&[0, 0, 1]).unwrap();
    rows.get().unwrap().set(vec![(3, "c"), (1, "A"), (2, "b")]);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(structure(&commands), (vec![], vec![]), "{commands:?}");
    let after: Vec<String> = (0..3).map(|at| app.id_at(&[0, at]).unwrap()).collect();
    assert_eq!(
        after,
        vec![before[2].clone(), before[0].clone(), before[1].clone()]
    );
    assert_eq!(app.id_at(&[0, 1, 1]).as_deref(), Some(field.as_str()));
    assert_eq!(
        app.node(&field).unwrap().extra().value.as_deref(),
        Some("A")
    );
}

/// A region inside a region's run: the outer run takes over the inner region with what it built;
/// the inner one runs again on its own and takes over its own nodes.
#[test]
fn nested_regions_take_over_at_each_level() {
    let state = slot::<(u32, u32)>();
    let shared = state.clone();
    let mut app = Headless::new(
        move || {
            let now = signal((0u32, 0u32));
            shared.set(Some(now));
            view! { <Column>{move || {
                let outer = now.get().0;
                view! { <Row><Text>{outer}</Text><Column>{move || {
                    let inner = now.get().1.to_string();
                    view! { <Row><Count /><Input id="inner" value={inner} /></Row> }
                }}</Column></Row> }
            }}</Column> }
        },
        None,
    );
    app.fire(&[0, 0, 1, 0, 0], "onClick", &[]).unwrap();
    for next in [(1, 0), (1, 1), (2, 2)] {
        state.get().unwrap().set(next);
        app.advance(Duration::ZERO);
        let commands = app.commands();
        assert_eq!(
            structure(&commands),
            (vec![], vec![]),
            "{next:?}: {commands:?}"
        );
        assert_eq!(
            app.node("inner").unwrap().extra().value.as_deref(),
            Some(next.1.to_string().as_str())
        );
        assert!(
            format!("{:?}", node_at(&mut app, &[0, 0, 1, 0, 0])).contains("count 1"),
            "{next:?}"
        );
    }
}

thread_local! {
    static MOUNTS: Cell<u32> = const { Cell::new(0) };
    static UNMOUNTS: Cell<u32> = const { Cell::new(0) };
}

fn Mounts() -> impl View {
    on_mount(|| {
        MOUNTS.with(|n| n.set(n.get() + 1));
        on_cleanup(|| UNMOUNTS.with(|n| n.set(n.get() + 1)));
    });
    view! { <Text>"mounted"</Text> }
}

/// A component a rerun takes over does not mount again (TSX's would); its mount's cleanup runs
/// once, when it goes for good.
#[test]
fn a_taken_over_component_mounts_once() {
    let state = slot::<(bool, u32)>();
    let shared = state.clone();
    let mut app = Headless::new(
        move || {
            let now = signal((true, 0u32));
            shared.set(Some(now));
            view! { <Column>{move || {
                let (shown, runs) = now.get();
                view! { <Row><Text>{runs}</Text>{shown.then(|| view! { <Mounts /> })}</Row> }
            }}</Column> }
        },
        None,
    );
    assert_eq!(MOUNTS.with(Cell::get), 1);
    state.get().unwrap().set((true, 1));
    app.advance(Duration::ZERO);
    assert_eq!((MOUNTS.with(Cell::get), UNMOUNTS.with(Cell::get)), (1, 0));
    state.get().unwrap().set((false, 2));
    app.advance(Duration::ZERO);
    assert_eq!((MOUNTS.with(Cell::get), UNMOUNTS.with(Cell::get)), (1, 1));
}

/// Runs dispose what they leave behind: as many reactive nodes and elements after each run.
#[test]
fn reruns_leave_nothing_behind() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                let even = run.is_multiple_of(2).then(|| view! { <Count /> });
                view! { <Row><Text>{run}</Text><Count /><Input value="x" /><Mounts />{even}</Row> }
            }}</Column> }
        },
        None,
    );
    tick.get().unwrap().set(2);
    app.advance(Duration::ZERO);
    let (nodes, elements) = (live_nodes(), dom::with(|dom| dom.len()));
    for run in 3..21 {
        tick.get().unwrap().set(run);
        app.advance(Duration::ZERO);
        if run.is_multiple_of(2) {
            assert_eq!(
                (live_nodes(), dom::with(|dom| dom.len())),
                (nodes, elements),
                "run {run}"
            );
        }
    }
    let (all, start) = (live_nodes(), dom::with(|dom| dom.len()));
    drop(app);
    assert!(live_nodes() < all && dom::with(|dom| dom.len()) < start);
}

/// An element renamed to the id of an element going in the same flush, written before it and after
/// it, of the same kind (it takes the node over) and of another: native takes what is sent, and the
/// id names the renamed element.
#[test]
fn an_element_renamed_to_the_id_of_one_going_in_the_same_flush() {
    for (first, same_kind) in [(true, true), (false, true), (true, false), (false, false)] {
        let gone = slot::<bool>();
        let shared = gone.clone();
        let mut app = Headless::new(
            move || {
                let now = signal(false);
                shared.set(Some(now));
                let going = move || {
                    let shown = !now.get();
                    match (shown, same_kind) {
                        (false, _) => Node::empty(),
                        (true, true) => {
                            view! { <Row id="b"><Text>"going"</Text></Row> }.into_node()
                        }
                        (true, false) => view! { <Text id="b">"going"</Text> }.into_node(),
                    }
                };
                let renamed = view! { <Row id={move || if now.get() { "b" } else { "a" }.to_string()}><Text>"renamed"</Text></Row> };
                if first {
                    view! { <Column>{renamed}{going}</Column> }.into_node()
                } else {
                    view! { <Column>{going}{renamed}</Column> }.into_node()
                }
            },
            None,
        );
        gone.get().unwrap().set(true);
        app.advance(Duration::ZERO);
        assert!(app.node("a").is_none(), "{first} {same_kind}");
        assert_eq!(
            app.node("b").unwrap().children[0].text,
            "renamed",
            "{first} {same_kind}"
        );
        assert_eq!(app.id_at(&[0, 0]).as_deref(), Some("b"));
    }
}

/// Two live elements swapping their ids, of one kind and of two: the ids follow the elements.
#[test]
fn two_live_elements_swap_their_ids() {
    let swap = slot::<bool>();
    let shared = swap.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(false);
            shared.set(Some(now));
            view! { <Column>
                <Row id={move || if now.get() { "y" } else { "x" }.to_string()}><Text>"first"</Text></Row>
                <Text id={move || if now.get() { "x" } else { "y" }.to_string()}>"second"</Text>
                <Row id={move || if now.get() { "q" } else { "p" }.to_string()}><Text>"third"</Text></Row>
                <Row id={move || if now.get() { "p" } else { "q" }.to_string()}><Text>"fourth"</Text></Row>
            </Column> }
        },
        None,
    );
    for now in [true, false, true] {
        swap.get().unwrap().set(now);
        app.advance(Duration::ZERO);
        let order: Vec<String> = (0..4).map(|at| app.id_at(&[0, at]).unwrap()).collect();
        let expected = if now {
            ["y", "x", "q", "p"]
        } else {
            ["x", "y", "p", "q"]
        };
        assert_eq!(order, expected);
        assert_eq!(app.node(expected[1]).unwrap().text, "second");
        assert_eq!(app.node(expected[2]).unwrap().children[0].text, "third");
    }
}

/// A list whose items change so that an id goes from one item to another in one flush (another
/// key, another kind, under a new parent): native takes what is sent, the id names the new item.
#[test]
fn a_list_reusing_an_id_for_another_item() {
    type Item = (u32, &'static str, bool);
    let items = slot::<Vec<Item>>();
    let shared = items.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(vec![(1, "x", true), (2, "y", true)]);
            shared.set(Some(now));
            view! { <Column>
                {move || now.get().into_iter().map(|(key, id, row)| if row {
                    view! { <Row key={key} id={id}><Text>{key}</Text></Row> }.into_node()
                } else {
                    view! { <Column key={key}><Text id={id}>{key}</Text></Column> }.into_node()
                }).collect::<Vec<_>>()}
                <For each={move || now.get()} key={|item: &Item| item.0}>{move |(key, id, _): Item| view! { <Row id={format!("for-{id}")}><Text>{key}</Text></Row> }}</For>
            </Column> }
        },
        None,
    );
    let steps: [Vec<Item>; 4] = [
        vec![(3, "x", true), (2, "y", true)],
        vec![(4, "y", true), (5, "x", false)],
        vec![(6, "x", false), (7, "y", true)],
        vec![(8, "x", true), (9, "y", false)],
    ];
    for step in steps {
        items.get().unwrap().set(step.clone());
        app.advance(Duration::ZERO);
        for (at, (key, id, row)) in step.iter().enumerate() {
            let node = app.node(id).unwrap_or_else(|| panic!("{step:?}: {id}"));
            let text = if *row {
                node.children[0].text.clone()
            } else {
                node.text.clone()
            };
            assert_eq!(text, key.to_string(), "{step:?}");
            assert_eq!(
                app.node(&format!("for-{id}")).unwrap().children[0].text,
                key.to_string(),
                "{step:?}"
            );
            let _ = at;
        }
    }
}

/// An element renamed away from `b` while another element is given `b` in the same flush (written
/// after it and before it; of the same kind, which takes its old node over, and of another): native
/// takes what is sent, each id names the element given it.
#[test]
fn an_id_renamed_away_goes_to_another_element_in_the_same_flush() {
    for (first, same_kind) in [(true, true), (false, true), (true, false), (false, false)] {
        let state = slot::<bool>();
        let shared = state.clone();
        let mut app = Headless::new(
            move || {
                let now = signal(false);
                shared.set(Some(now));
                let renamed = view! { <Row id={move || if now.get() { "c" } else { "b" }.to_string()}><Text>"renamed"</Text></Row> };
                let given = move || {
                    now.get().then(|| {
                        if same_kind {
                            view! { <Row id="b"><Text>"given"</Text></Row> }.into_node()
                        } else {
                            view! { <Text id="b">"given"</Text> }.into_node()
                        }
                    })
                };
                if first {
                    view! { <Column>{renamed}{given}</Column> }.into_node()
                } else {
                    view! { <Column>{given}{renamed}</Column> }.into_node()
                }
            },
            None,
        );
        state.get().unwrap().set(true);
        app.advance(Duration::ZERO);
        let case = format!("written first: {first}, same kind: {same_kind}");
        assert_eq!(
            app.node("c")
                .map(|node| node.children[0].text.clone())
                .as_deref(),
            Some("renamed"),
            "{case}"
        );
        let given = app.node("b").unwrap_or_else(|| panic!("{case}"));
        assert_eq!(
            if same_kind {
                given.children[0].text.clone()
            } else {
                given.text.clone()
            },
            "given",
            "{case}"
        );
    }
}

/// `fire` reaches what a native click reaches: a scene entity's `onClick` (its index from TSX's
/// argument).
#[test]
fn fire_clicks_a_scene_entity_as_a_native_click_does() {
    let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = heard.clone();
    let mut app = Headless::new(
        move || {
            let seen = seen.clone();
            view! { <Scene><Instances id="dots" geometry={{ r#type: "box" }} instances={vec![0.0; 14]} onClick={move |event: crate::components::ScenePointerEvent| seen.borrow_mut().push(event.index)} /></Scene> }
        },
        None,
    );
    app.fire(&[0, 0], "onClick", &[json!(1)]).unwrap();
    app.fire(&[0, 0], "onClick", &[json!({ "x": 1 })]).unwrap();
    assert_eq!(*heard.borrow(), [Some(1), None]);
}

/// Literals built at compile time (an alias's, `color: "red"`; between spreads; `{"…"}`; `'l'`)
/// show what `style!` and the plain forms show.
#[test]
fn constants_built_at_compile_time_show_as_at_run_time() {
    type Render = fn() -> Node;
    let pairs: [(Render, Render); 4] = [
        (
            || view! { <div id="a" style={{ color: "red", backgroundColor: "#00f", borderRadius: 4, flexDirection: "column", alignItems: "flex-start", justifyContent: "space-between", flexWrap: "wrap", gridAutoFlow: "column" }}>"x"</div> },
            || view! { <div id="a" style={crate::__private::style! { color: "red", backgroundColor: "#00f", borderRadius: 4, flexDirection: "column", alignItems: "flex-start", justifyContent: "space-between", flexWrap: "wrap", gridAutoFlow: "column" }}>"x"</div> },
        ),
        (
            || view! { <div id="a" style={{ foreground: "green", color: "red", borderRadius: 8, radius: 2 }}>"x"</div> },
            || view! { <div id="a" style={crate::__private::style! { foreground: "green", color: "red", borderRadius: 8, radius: 2 }}>"x"</div> },
        ),
        (
            || {
                let base = crate::__private::style! { padding: 2, foreground: "green" };
                view! { <div id="a" style={{ margin: 1, ...base, padding: 6, color: "red" }}>"x"</div> }
            },
            || {
                let base = crate::__private::style! { padding: 2, foreground: "green" };
                view! { <div id="a" style={crate::__private::style! { margin: 1, ..base, padding: 6, color: "red" }}>"x"</div> }
            },
        ),
        (
            || view! { <div id="a" class={"p-4"} className="flex" ariaLabel='l'>"x"</div> },
            || view! { <div id="a" class="p-4" className="flex" ariaLabel="l">"x"</div> },
        ),
    ];
    for (case, (built, plain)) in pairs.into_iter().enumerate() {
        let mut fixed = Headless::new(built, None);
        let got = shown(&mut fixed);
        drop(fixed);
        let mut fresh = Headless::new(plain, None);
        let want = shown(&mut fresh);
        assert!(
            got == want,
            "case {case}: {}",
            difference(&want, &got, String::from("document"))
        );
    }
}

/// An app's components named as tarve's (`view!` sees only names): their props take what their
/// types take, never a union of tarve's, and `renderItem` is theirs whatever its closure; tarve's
/// own List still renders a row of its item alone for `|item, _| …`.
mod named_as_tarves {
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[component]
    fn Text(level: String, children: Children) -> impl View {
        let children = children.build();
        view! { <span id="t" ariaLabel={level}>{children}</span> }
    }

    #[component]
    fn List(renderItem: Callback<u32>) -> impl View {
        renderItem.call(1);
        renderItem.call(2);
        view! { <span id="l">"l"</span> }
    }

    #[test]
    fn an_apps_component_named_as_tarves_is_the_apps() {
        let mut app = Headless::new(
            || view! { <Column><Text level="h1">"x"</Text></Column> },
            None,
        );
        let text = app.node("t").map(|node| {
            node.children
                .first()
                .map_or(node.text.clone(), |child| child.text.clone())
        });
        assert_eq!(text.as_deref(), Some("x"));
        drop(app);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let heard = seen.clone();
        let _app = Headless::new(
            move || {
                let heard = heard.clone();
                view! { <List renderItem={move |i| heard.borrow_mut().push(i)}/> }
            },
            None,
        );
        assert_eq!(*seen.borrow(), [1, 2]);
    }

    #[test]
    fn tarves_list_renders_an_item_alone_when_its_index_goes_unread() {
        let items = signal(vec![String::from("a"), String::from("b")]);
        let built = Rc::new(std::cell::Cell::new(0));
        let count = built.clone();
        let mut app = Headless::new(
            move || {
                let count = count.clone();
                view! { <crate::components::List id="list" items={items} keyForItem={|item: &String, _| item.clone()} renderItem={move |item: String, _| { count.set(count.get() + 1); view! { <Row>{item}</Row> } }}/> }
            },
            None,
        );
        assert_eq!(built.get(), 2);
        items.set(vec![String::from("b"), String::from("a")]);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(
            built.get(),
            2,
            "rows that only moved are not rendered again"
        );
        drop(app);
    }
}

/// A field named by `use_id` (React's `useId` pattern: a label naming its input).
fn IdLabelled() -> impl View {
    let id = use_id();
    view! { <Column><label htmlFor={id.clone()}>"Name"</label><input id={id} defaultValue="start" /></Column> }
}

/// A component naming its field with `use_id` keeps the field's node over a rerun: its id stays.
#[test]
fn a_use_id_field_keeps_its_node_over_a_rerun() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Row><Text>{run}</Text><IdLabelled /></Row> }
            }}</Column> }
        },
        None,
    );
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(
        structure(&commands),
        (vec![], vec![]),
        "nodes made again: {commands:?}"
    );
}

/// A Tooltip without `id` (its parts named by `use_id`) keeps its trigger over a rerun.
#[test]
fn a_tooltip_without_id_keeps_its_trigger_over_a_rerun() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Row><Text>{run}</Text><Tooltip trigger={<Button>"A"</Button>} content="Tip" /></Row> }
            }}</Column> }
        },
        None,
    );
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(
        structure(&commands),
        (vec![], vec![]),
        "nodes made again: {commands:?}"
    );
}

/// A Menubar without `id` (its items named after an id it makes) keeps its open menu's items over a
/// rerun: the id it made stays.
#[test]
fn a_menubar_without_id_keeps_its_items_over_a_rerun() {
    use crate::components::{MenubarItem, MenubarMenu};
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                let items = vec![MenubarItem { value: "undo".into(), label: "Undo".into(), ..MenubarItem::default() }];
                let menus = vec![MenubarMenu { value: "edit".into(), label: "Edit".into(), items, ..MenubarMenu::default() }];
                view! { <Row><Text>{run}</Text><Menubar openMenu="edit" menus={menus} /></Row> }
            }}</Column> }
        },
        None,
    );
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(
        structure(&commands),
        (vec![], vec![]),
        "nodes made again: {commands:?}"
    );
}

/// A helper returning markup (a plain function, as Rust apps split views).
fn helper_field(value: &'static str) -> Node {
    view! { <input defaultValue={value} /> }.into_node()
}

/// A helper call left out this run hands nothing to the next call of the same helper: the second
/// field keeps its node and its typed text (its slot among the children did not change).
#[test]
fn a_helper_left_out_hands_nothing_to_the_next_call() {
    let first = slot::<bool>();
    let shared = first.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(true);
            shared.set(Some(now));
            view! { <Column>{move || {
                let first = now.get();
                view! { <Row>{first.then(|| helper_field("a"))}{helper_field("b")}</Row> }
            }}</Column> }
        },
        None,
    );
    let (a, b) = (
        app.id_at(&[0, 0, 0]).unwrap(),
        app.id_at(&[0, 0, 1]).unwrap(),
    );
    app.send(
        Event::Change(TextValue {
            id: b.clone(),
            value: "typed b".into(),
            edits: None,
        }),
        false,
    );
    let _ = app.commands();
    first.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(
        structure(&commands),
        (vec![], vec![a.clone()]),
        "{commands:?}"
    );
    assert!(
        !format!("{commands:?}").contains("\"b\""),
        "nothing puts b's default back: {commands:?}"
    );
    let held = dom::with(|dom| {
        dom.key_of(&b)
            .and_then(|key| dom.get(key)?.compiled.as_ref()?.value().cloned())
    });
    assert_eq!(
        (app.id_at(&[0, 0, 0]), held.as_deref()),
        (Some(b.clone()), Some("typed b")),
        "b keeps its node and text (a was {a})"
    );
}

/// A helper returning keyed markup (keys unique within each list it builds).
fn keyed_counts(keys: &[u32]) -> Vec<Node> {
    keys.iter()
        .map(|key| view! { <Count key={*key} /> }.into_node())
        .collect()
}

/// Two lists a helper builds in one parent, with keys unique within each (React's rule): a rerun
/// keeps each counter's count and node.
#[test]
fn keys_of_two_lists_from_one_helper_do_not_collide() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Row><Text>{run}</Text>{keyed_counts(&[1])}{keyed_counts(&[1])}</Row> }
            }}</Column> }
        },
        None,
    );
    app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
    app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
    app.fire(&[0, 0, 2], "onClick", &[]).unwrap();
    let shows = |app: &mut Headless, at: usize| format!("{:?}", node_at(app, &[0, 0, at]));
    assert!(shows(&mut app, 1).contains("count 2") && shows(&mut app, 2).contains("count 1"));
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    let (first, second) = (shows(&mut app, 1), shows(&mut app, 2));
    assert!(
        first.contains("count 2") && second.contains("count 1"),
        "counts after the rerun: {first} / {second}"
    );
    assert_eq!(
        structure(&commands),
        (vec![], vec![]),
        "nodes made again: {commands:?}"
    );
}

/// A `<For>` row whose item changed renders again, taking over its nodes (its field and its
/// component's count stay); an unchanged row is not touched; a row whose item moved up a place
/// (removed above it) keeps its nodes too.
#[test]
fn a_for_row_renders_again_when_its_item_changes() {
    let items = slot::<Vec<(u32, String, usize)>>();
    let shared = items.clone();
    let renders = Rc::new(Cell::new(0));
    let counted = renders.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(vec![
                (1, "a".to_string(), 0),
                (2, "b".to_string(), 1),
                (3, "c".to_string(), 2),
            ]);
            shared.set(Some(now));
            let counted = counted.clone();
            view! { <Column><For each={move || now.get()} key={|item: &(u32, String, usize)| item.0}>{move |item: (u32, String, usize)| {
                counted.set(counted.get() + 1);
                let shown = format!("{} at {}", item.1, item.2);
                view! { <Row><Text>{shown}</Text><Input value={item.1} /><Count /></Row> }
            }}</For></Column> }
        },
        None,
    );
    assert_eq!(renders.replace(0), 3);
    let rows: Vec<String> = (0..3).map(|at| app.id_at(&[0, at]).unwrap()).collect();
    app.fire(&[0, 0, 2], "onClick", &[]).unwrap();
    let _ = app.commands();
    items.get().unwrap().set(vec![
        (1, "a!".to_string(), 0),
        (2, "b".to_string(), 1),
        (3, "c".to_string(), 2),
    ]);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(structure(&commands), (vec![], vec![]), "{commands:?}");
    assert_eq!(renders.replace(0), 1, "only the changed row");
    assert_eq!(app.id_at(&[0, 0]).as_deref(), Some(rows[0].as_str()));
    assert_eq!(
        node_at(&mut app, &[0, 0, 1]).extra().value.as_deref(),
        Some("a!")
    );
    assert!(format!("{:?}", node_at(&mut app, &[0, 0, 2])).contains("count 1"));
    items
        .get()
        .unwrap()
        .set(vec![(1, "a!".to_string(), 0), (3, "c".to_string(), 1)]);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(
        structure(&commands),
        (vec![], vec![rows[1].clone()]),
        "{commands:?}"
    );
    assert_eq!(renders.replace(0), 1, "the row that moved up");
    assert_eq!(
        (app.id_at(&[0, 0]), app.id_at(&[0, 1])),
        (Some(rows[0].clone()), Some(rows[2].clone()))
    );
    assert_eq!(node_at(&mut app, &[0, 1, 0]).text, "c at 1");
}

/// `use_id` written in an attribute (React: `<input id={useId()} />` in the render body).
fn InlineId() -> impl View {
    view! { <input id={use_id()} defaultValue="x" /> }
}

/// A `use_id` written in an attribute keeps its id (and the field its node) over a rerun.
#[test]
fn a_use_id_written_in_an_attribute_keeps_its_id_over_a_rerun() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Row><Text>{run}</Text><InlineId /></Row> }
            }}</Column> }
        },
        None,
    );
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    assert_eq!(
        structure(&commands),
        (vec![], vec![]),
        "nodes made again: {commands:?}"
    );
}
