//! A text's content compiled: styled runs following their signals, controls laid out inside it.
#![allow(non_snake_case)]

use crate::components::popover::testing::{differ, live, pad, same_as_fresh};
use crate::dom;
use crate::prelude::*;
use crate::style::{Style, StyleKey};
use crate::testing::Headless;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tarve_native::host::{Click, Command, Event};

/// `view` with a signal at `a`, then at `b` (what a fresh render at `b` shows), back at `a` (its
/// first render) and at `b` again (a fresh render's).
fn round_trip<T: Clone + PartialEq + 'static, V: View + 'static>(
    a: T,
    b: T,
    view: impl Fn(Signal<T>) -> V + Clone + 'static,
) {
    let (mut app, value) = live(a.clone(), view.clone());
    let first = app.document();
    value.set(b.clone());
    app.advance(Duration::ZERO);
    assert_ne!(first["root"], app.document()["root"], "the change shows");
    value.set(a);
    app.advance(Duration::ZERO);
    let mut differences = Vec::new();
    differ(
        &app.document()["root"],
        &first["root"],
        "root",
        &mut differences,
    );
    assert!(
        differences.is_empty(),
        "changed back, unlike its first render:\n{}",
        differences.join("\n")
    );
    value.set(b.clone());
    same_as_fresh(app, move || view(signal(b)));
}

/// The style rust/parity's reactive check pairs with classes: a key no run takes, then a run key.
fn pair(padded: bool) -> Style {
    let style = Style::new().with(StyleKey::ZIndex, 2.0);
    if padded {
        style.with(StyleKey::Padding, 3.0)
    } else {
        style
    }
}

/// Each phrasing element's `color`, `size`, `weight`, `style` and classes beside a bound `style`
/// follow their signals: on its own (an anonymous text holding it) and as a run inside a text.
macro_rules! phrasing_follows {
    ($($tag:tt)*) => {$(
        round_trip(String::from("#ff0000"), String::from("#0000ff"), |c: Signal<String>| view! { <$tag color={move || c.get()}>"sweep"</$tag> });
        round_trip(12.0, 20.0, |s: Signal<f64>| view! { <$tag size={move || s.get()}>"sweep"</$tag> });
        round_trip(300.0, 800.0, |w: Signal<f64>| view! { <$tag weight={move || w.get()}>"sweep"</$tag> });
        round_trip(pad(4.0), pad(5.0), |p: Signal<Style>| view! { <$tag style={move || p.get()}>"sweep"</$tag> });
        round_trip(false, true, |on: Signal<bool>| view! { <$tag class="p-2 rounded-md bg-zinc-100 text-red-500" style={move || pair(on.get())}>"sweep"</$tag> });
        round_trip(String::from("#ff0000"), String::from("#0000ff"), |c: Signal<String>| view! { <Text>"a " <$tag color={move || c.get()}>"sweep"</$tag> " c"</Text> });
        round_trip(12.0, 20.0, |s: Signal<f64>| view! { <Text>"a " <$tag size={move || s.get()}>"sweep"</$tag></Text> });
        round_trip(pad(4.0), pad(5.0), |p: Signal<Style>| view! { <Text><$tag style={move || p.get()}>"sweep"</$tag> " c"</Text> });
    )*};
}

/// A position variant a signal brings folds by where its element is among its siblings (Chrome's
/// `:first-child`, `:nth-child`), as a first render with it does.
#[test]
fn position_variants_a_signal_brings_fold_as_a_first_render_does() {
    let painted = |doc: serde_json::Value, at: usize| {
        doc["root"]["children"][0]["children"][at]["style"]["background"].is_string()
    };
    for class in ["first:bg-red-500", "odd:bg-red-500"] {
        let view = |c: Signal<String>| view! { <div><div class={move || c.get()}>"b"</div><span>"a"</span></div> };
        assert!(
            painted(live(String::from(class), view).0.document(), 0),
            "{class} on a first child"
        );
        round_trip(String::new(), String::from(class), view);
    }
    for class in ["last:bg-red-500", "even:bg-red-500"] {
        let view = |c: Signal<String>| view! { <div><span>"a"</span><div class={move || c.get()}>"b"</div></div> };
        assert!(
            painted(live(String::from(class), view).0.document(), 1),
            "{class} on a second and last child"
        );
        round_trip(String::new(), String::from(class), view);
    }
}

#[test]
fn phrasing_props_follow_their_signals() {
    phrasing_follows!(abbr b cite code del dfn em i ins kbd mark s samp small strong sub sup u var);
}

#[test]
fn nested_runs_follow_their_signals() {
    let colors = (String::from("#ff0000"), String::from("#0000ff"));
    round_trip(
        colors.0.clone(),
        colors.1.clone(),
        |c: Signal<String>| view! { <b>"a " <i color={move || c.get()}>"b"</i></b> },
    );
    round_trip(
        colors.0.clone(),
        colors.1.clone(),
        |c: Signal<String>| view! { <Text>"x " <b>"a " <i color={move || c.get()}>"b"</i></b></Text> },
    );
    round_trip(
        300.0,
        800.0,
        |w: Signal<f64>| view! { <b weight={move || w.get()}>"a " <i>"b"</i></b> },
    );
    round_trip(
        300.0,
        800.0,
        |w: Signal<f64>| view! { <Text><b weight={move || w.get()}>"a " <strong>"b"</strong></b></Text> },
    );
}

#[test]
fn runs_in_regions_follow_their_signals() {
    round_trip(
        false,
        true,
        |on: Signal<bool>| view! { <Text>"a " {move || on.get().then(|| view! { <b>"bold"</b> })} " c"</Text> },
    );
    round_trip(false, true, |on: Signal<bool>| {
        view! {
            <Text>"a " {move || if on.get() { view! { <i>"it"</i> } } else { view! { <b>"bold"</b> } }} " c"</Text>
        }
    });
    round_trip(
        false,
        true,
        |on: Signal<bool>| view! { <b>"a " {move || on.get().then(|| view! { <i>"it"</i> })}</b> },
    );
    round_trip(vec![1, 2], vec![2, 3, 1], |rows: Signal<Vec<i32>>| {
        view! {
            <Text>"rows: " <For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <b color={if row % 2 == 0 { "#ff0000" } else { "#0000ff" }}>{row}" "</b> }}</For></Text>
        }
    });
    round_trip(
        String::from("#ff0000"),
        String::from("#0000ff"),
        |c: Signal<String>| {
            view! {
                <Column><For each={move || vec![1, 2]} key={|row: &i32| *row}>{move |row: i32| view! { <Text>"row " <b color={move || c.get()}>{row}</b></Text> }}</For></Column>
            }
        },
    );
}

#[test]
fn runs_follow_the_style_and_font_they_differ_from() {
    // `bolder` is 700 over 400, 900 over 700.
    round_trip(
        400.0,
        700.0,
        |w: Signal<f64>| view! { <Text weight={move || w.get()}>"a " <b>"bold"</b></Text> },
    );
    // `smaller` is the inherited size over 1.2.
    round_trip(14.0, 20.0, |s: Signal<f64>| {
        view! {
            <View style={move || Style::new().with(StyleKey::FontSize, s.get())}><Text>"a " <small>"small"</small></Text></View>
        }
    });
    round_trip(
        14.0,
        20.0,
        |s: Signal<f64>| view! { <View style={move || Style::new().with(StyleKey::FontSize, s.get())}><sub>"sub"</sub></View> },
    );
}

/// The commands a change sent, as the ids of the nodes each patches or sets.
fn sent(app: &mut Headless) -> Vec<(&'static str, Vec<String>)> {
    app.commands()
        .into_iter()
        .map(|command| {
            let (what, mut ids): (_, Vec<String>) = match command {
                Command::Patch { nodes } => {
                    ("patch", nodes.into_iter().map(|node| node.id).collect())
                }
                Command::SetNodes { nodes } => (
                    "set",
                    nodes.into_iter().map(|set| set.id.to_string()).collect(),
                ),
                other => panic!("unexpected {other:?}"),
            };
            ids.sort();
            (what, ids)
        })
        .collect()
}

#[test]
fn a_run_change_sends_only_the_text_it_is_in() {
    let (mut app, phase) = live(0, |phase: Signal<usize>| {
        view! {
            <Column>
                <Text id="t">"a " <b color={move || String::from(if phase.get() == 0 { "#ff0000" } else { "#0000ff" })}>"b"</b> " "
                    <i aria-label={move || dom::attr::AttrValue::from(if phase.get() == 2 { "two" } else { "one" })}>"c"</i></Text>
                <Text id="other">"other " <b>"x"</b></Text>
                <b id="loose" size={move || if phase.get() == 0 { 12.0 } else { 20.0 }}>"loose"</b>
            </Column>
        }
    });
    let _ = app.commands();
    let both = vec![("patch", vec![String::from("loose"), String::from("t")])];
    phase.set(1);
    app.advance(Duration::ZERO);
    assert_eq!(
        sent(&mut app),
        both,
        "each text holding a changed run, patched once"
    );
    phase.set(2);
    app.advance(Duration::ZERO);
    assert!(
        sent(&mut app).is_empty(),
        "a prop no run shows changes nothing"
    );
    phase.set(0);
    app.advance(Duration::ZERO);
    assert_eq!(sent(&mut app), both);
}

#[test]
fn an_anonymous_texts_run_is_named_apart_from_it() {
    for id in [None, Some("hit")] {
        let clicks = Rc::new(Cell::new(0));
        let heard = clicks.clone();
        let mut app = Headless::new(
            move || match id {
                Some(id) => {
                    view! { <b id={id} onClick={move |_| heard.set(heard.get() + 1)}>"press"</b> }
                        .into_node()
                }
                None => view! { <b onClick={move |_| heard.set(heard.get() + 1)}>"press"</b> }
                    .into_node(),
            },
            None,
        );
        let text = app.document()["root"]["children"][0].clone();
        let (node, run) = (
            text["id"].as_str().unwrap().to_string(),
            text["runs"][0]["id"].as_str().unwrap().to_string(),
        );
        assert_eq!(
            run,
            format!("{node}/run:0"),
            "the run is the element's, the node the text's"
        );
        if let Some(id) = id {
            assert_eq!(node, id);
        }
        app.send(Event::Click(Click::of(&run)), true);
        assert_eq!(clicks.get(), 1, "a click on the run reaches the element");
    }
}

/// A clickable run a region builds again keeps the name it had while its text takes over its node:
/// a click on it after the run reaches the new element, also when the text changed.
#[test]
fn a_run_built_again_by_a_region_answers_to_its_node() {
    let clicks = Rc::new(Cell::new(0));
    let heard = clicks.clone();
    let tick = signal(0);
    let mut app = Headless::new(
        move || {
            let heard = heard.clone();
            view! { <Column>{move || {
                let shown = tick.get();
                let heard = heard.clone();
                view! { <Text>{format!("press {shown} ")}<b onClick={move |_| heard.set(heard.get() + 1)}>"here"</b></Text> }
            }}</Column> }
        },
        None,
    );
    let text = app.document()["root"]["children"][0]["children"][0].clone();
    let (node, run) = (
        text["id"].as_str().unwrap().to_string(),
        text["runs"][0]["id"].as_str().unwrap().to_string(),
    );
    tick.set(1);
    app.advance(Duration::ZERO);
    let text = app.document()["root"]["children"][0]["children"][0].clone();
    assert_eq!(
        text["id"].as_str(),
        Some(node.as_str()),
        "the text keeps its node"
    );
    assert_eq!(text["text"].as_str(), Some("press 1 here"));
    assert_eq!(
        text["runs"][0]["id"].as_str(),
        Some(run.as_str()),
        "the run keeps its name"
    );
    app.send(Event::Click(Click::of(&run)), true);
    assert_eq!(
        clicks.get(),
        1,
        "a click on the run reaches the element built again"
    );
}

/// `inert` is global: the anonymous text a phrasing element is the box of takes it, as TSX's
/// reconciler gives it to the Text the element expands to; a run inside a text has none, nor does
/// its text (TSX: `<b inert>sweep</b>` is an inert text, `<Text>a <b inert>sweep</b> c</Text>` not).
#[test]
fn an_anonymous_text_takes_its_elements_inert() {
    let text = first(|| view! { <b inert={true}>"sweep"</b> });
    assert_eq!(
        (text["kind"].as_str(), text["inert"].as_bool()),
        (Some("text"), Some(true))
    );
    let text = first(|| view! { <sub inert={true}>"sweep"</sub> });
    assert_eq!(text["inert"].as_bool(), Some(true));
    assert_eq!(
        first(|| view! { <b inert={false}>"sweep"</b> })["inert"].as_bool(),
        Some(false)
    );
    round_trip(
        false,
        true,
        |on: Signal<bool>| view! { <b inert={move || on.get()}>"sweep"</b> },
    );
    let text = first(|| view! { <Text>"a " <b inert={true}>"sweep"</b> " c"</Text> });
    assert_eq!(
        (text["text"].as_str(), text["inert"].as_bool()),
        (Some("a sweep c"), Some(false))
    );
    assert_eq!(
        text["runs"],
        serde_json::json!([{ "start": 2, "end": 7, "style": { "fontWeight": 700 } }])
    );
    let (app, on) = live(
        false,
        |on: Signal<bool>| view! { <Text>"a " <b inert={move || on.get()}>"sweep"</b> " c"</Text> },
    );
    on.set(true);
    same_as_fresh(
        app,
        || view! { <Text>"a " <b inert={true}>"sweep"</b> " c"</Text> },
    );
}

/// The phrasing tags are TSX's (inline-text.ts `INLINE_TAG_NAMES`), and only they.
#[test]
fn the_phrasing_tags_are_tsxs() {
    macro_rules! kinds {
        ($($tag:ident)*) => { [$(<crate::elements::$tag as crate::elements::Tag>::kind()),*] };
    }
    let phrasing = kinds!(Span Strong B Em I Cite Var Dfn U Ins S Del Code Kbd Samp Mark Small Sub Sup A Abbr LabelElement Br);
    let names: Vec<&str> = phrasing
        .iter()
        .filter(|kind| kind.phrasing)
        .map(|kind| kind.name)
        .collect();
    let tsx = [
        "span", "strong", "b", "em", "i", "cite", "var", "dfn", "u", "ins", "s", "del", "code",
        "kbd", "samp", "mark", "small", "sub", "sup", "a", "abbr", "label", "br",
    ];
    assert_eq!(names, tsx);
    for kind in kinds!(Div P H1 Pre)
        .into_iter()
        .chain([<crate::components::TextTag as crate::elements::Tag>::kind()])
    {
        assert!(!kind.phrasing, "{} is no phrasing", kind.name);
    }
}

/// The first node under the window of `view`.
fn first<V: View + 'static>(view: impl FnOnce() -> V + 'static) -> serde_json::Value {
    let mut app = Headless::new(view, None);
    app.document()["root"]["children"][0].take()
}

/// The kinds of a node's children.
fn kinds(node: &serde_json::Value) -> Vec<&str> {
    node["children"].as_array().map_or(Vec::new(), |children| {
        children
            .iter()
            .filter_map(|child| child["kind"].as_str())
            .collect()
    })
}

/// A control inside a text is a child of its node, U+FFFC where it lies in the text, as TSX lays it
/// out (inline-text.ts `INLINE_CONTROLS`; the values are what TSX renders for the same markup).
#[test]
fn controls_lie_in_their_text() {
    let text = first(|| view! { <Text>"a " <input type="checkbox" label="x" /> " b"</Text> });
    assert_eq!(
        (text["kind"].as_str(), text["text"].as_str()),
        (Some("text"), Some("a \u{FFFC} b"))
    );
    assert!(text["runs"].is_null());
    assert_eq!(kinds(&text), ["pressable"]);
    assert_eq!(text["children"][0]["control"]["role"], "checkbox");
    assert_eq!(text["children"][0]["control"]["label"], "x");
    assert_eq!(kinds(&text["children"][0]), ["view", "text"]);

    // In a run, the control's place takes the run's style.
    let text =
        first(|| view! { <Text>"a " <b>"bold " <input placeholder="n" /> " c"</b> " d"</Text> });
    assert_eq!(text["text"], "a bold \u{FFFC} c d");
    assert_eq!(
        text["runs"],
        serde_json::json!([{ "start": 2, "end": 12, "style": { "fontWeight": 700 } }])
    );
    assert_eq!(kinds(&text), ["input"]);
    assert_eq!(text["children"][0]["placeholder"], "n");

    // A control keeps its own size and takes the text's family (its font, inherited).
    let text = first(
        || view! { <Text style={{ fontSize: 20 }}>"a " <input placeholder="1" /><input placeholder="2" />" b"</Text> },
    );
    assert_eq!(text["text"], "a \u{FFFC}\u{FFFC} b");
    assert_eq!(kinds(&text), ["input", "input"]);
    for input in text["children"].as_array().unwrap() {
        assert_eq!(
            (
                input["style"]["fontSize"].as_f64(),
                input["style"]["fontFamily"].as_str()
            ),
            (Some(14.0), Some("system-ui"))
        );
    }

    // A phrasing element on its own: its anonymous text holds the control.
    let text = first(|| view! { <b>"x " <input placeholder="n" /></b> });
    assert_eq!(text["text"], "x \u{FFFC}");
    assert_eq!(
        text["runs"],
        serde_json::json!([{ "start": 0, "end": 5, "style": { "fontWeight": 700 } }])
    );
    assert_eq!(kinds(&text), ["input"]);

    // In a nested text.
    let text = first(
        || view! { <Text>"a " <Text size={20}>"big " <input placeholder="n" /></Text></Text> },
    );
    assert_eq!(text["text"], "a big \u{FFFC}");
    assert_eq!(
        text["runs"],
        serde_json::json!([{ "start": 2, "end": 9, "style": { "fontSize": 20 } }])
    );
    assert_eq!(kinds(&text), ["input"]);
}

/// Each form control's tag is one, whatever it expands to, and so are the components whose node
/// is an input, a text area or a text-only button (TSX: the element's type).
#[test]
fn every_form_control_lies_in_its_text() {
    let shown = |text: serde_json::Value| {
        (
            text["text"].as_str().map(str::to_string),
            kinds(&text)
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
    };
    let one = |kind: &str| (Some(String::from("a \u{FFFC}")), vec![kind.to_string()]);
    assert_eq!(
        shown(first(|| view! { <Text>"a " <button>"go"</button></Text> })),
        one("button")
    );
    assert_eq!(
        shown(first(
            || view! { <Text>"a " <button><b>"go"</b></button></Text> }
        )),
        one("pressable")
    );
    assert_eq!(
        shown(first(|| view! { <Text>"a " <Button>"go"</Button></Text> })),
        one("button")
    );
    assert_eq!(
        shown(first(
            || view! { <Text>"a " <Input placeholder="p" /></Text> }
        )),
        one("input")
    );
    assert_eq!(
        shown(first(|| view! { <Text>"a " <TextArea /></Text> })),
        one("textarea")
    );
    assert_eq!(
        shown(first(|| view! { <Text>"a " <textarea /></Text> })),
        one("textarea")
    );
    assert_eq!(
        shown(first(
            || view! { <Text>"a " <select><option value="1">"one"</option></select></Text> }
        )),
        one("column")
    );
    assert_eq!(
        shown(first(|| view! { <Text>"a " <meter value={0.5} /></Text> })),
        one("view")
    );
    assert_eq!(
        shown(first(
            || view! { <Text>"a " <progress value={0.5} /></Text> }
        )),
        one("view")
    );
    assert_eq!(
        shown(first(|| view! { <Text>"a " <input type="range" /></Text> })),
        one("slider")
    );
    assert_eq!(
        shown(first(
            || view! { <Text>"a " <input type="radio" name="g" value="1" label="one" /></Text> }
        )),
        one("column")
    );
    assert_eq!(
        shown(first(|| view! { <Text>"a " <input type="time" /></Text> })),
        one("input")
    );
}

/// What TSX refuses inside a text, refused with its message.
#[test]
fn what_tsx_refuses_inside_a_text_is_refused() {
    let refused = |view: fn() -> Node| {
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drop(Headless::new(view, None))
        }))
        .expect_err("refused");
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
            .unwrap_or_default()
    };
    let message = |name: &str| {
        format!(
            "<{name}> cannot be inside text; only phrasing elements (span, strong, em, a, code, br, input, button…) can."
        )
    };
    assert_eq!(
        refused(|| view! { <Text>"a " <Checkbox checked={false} label="x" /></Text> }.into_node()),
        message("pressable")
    );
    assert_eq!(
        refused(|| view! { <Text>"a " <Switch checked={false} label="s" /></Text> }.into_node()),
        message("pressable")
    );
    assert_eq!(
        refused(|| view! { <Text>"a " <Button><b>"x"</b></Button></Text> }.into_node()),
        message("pressable")
    );
    assert_eq!(
        refused(|| view! { <Text>"a " <div>"x"</div></Text> }.into_node()),
        message("div")
    );
    assert_eq!(
        refused(|| view! { <Text>"a " <p>"x"</p></Text> }.into_node()),
        message("p")
    );
    assert_eq!(
        refused(|| view! { <Text>"a " <h1>"x"</h1></Text> }.into_node()),
        message("h1")
    );
}

/// Controls shown, swapped and gone with what their text holds, each its own node (its props sent
/// to it alone), and compiled again with the font their text passes.
#[test]
fn controls_follow_their_signals() {
    round_trip(
        false,
        true,
        |on: Signal<bool>| view! { <Text>"a " {move || on.get().then(|| view! { <input placeholder="n" /> })} " b"</Text> },
    );
    round_trip(false, true, |on: Signal<bool>| {
        view! {
            <Text>"a " {move || if on.get() { view! { <button>"go"</button> } } else { view! { <input placeholder="n" /> } }} " b"</Text>
        }
    });
    round_trip(
        false,
        true,
        |on: Signal<bool>| view! { <b>"a " {move || on.get().then(|| view! { <input type="checkbox" label="x" /> })}</b> },
    );
    round_trip(
        String::from("serif"),
        String::from("monospace"),
        |family: Signal<String>| {
            view! {
                <View style={move || Style::new().with(StyleKey::FontFamily, family.get())}><Text>"a " <input placeholder="n" /></Text></View>
            }
        },
    );
    let (mut app, placeholder) = live(String::from("one"), |placeholder: Signal<String>| {
        view! {
            <Text id="t">"a " <input id="field" placeholder={move || placeholder.get()} /></Text>
        }
    });
    let _ = app.commands();
    placeholder.set(String::from("two"));
    app.advance(Duration::ZERO);
    assert_eq!(
        sent(&mut app),
        [("patch", vec![String::from("field")])],
        "the control alone"
    );
}

/// A control's reactive id follows its signal in a text, also inside the phrasing it lies in: a new
/// node under the new id, listed by the text.
#[test]
fn a_controls_reactive_id_follows_it_in_a_text() {
    let ids = (String::from("one"), String::from("two"));
    round_trip(
        ids.0.clone(),
        ids.1.clone(),
        |id: Signal<String>| view! { <Text>"a " <input id={move || id.get()} placeholder="n" /></Text> },
    );
    round_trip(ids.0.clone(), ids.1.clone(), |id: Signal<String>| {
        view! {
            <Text>"a " <b>"b " <i><input id={move || id.get()} placeholder="n" /></i></b> " c"</Text>
        }
    });
    round_trip(
        ids.0.clone(),
        ids.1.clone(),
        |id: Signal<String>| view! { <b>"b " <i><input id={move || id.get()} type="checkbox" label="x" /></i></b> },
    );
    // The text's own id: its new node holds the controls it had.
    round_trip(
        ids.0.clone(),
        ids.1.clone(),
        |id: Signal<String>| view! { <Text id={move || id.get()}>"a " <input id="field" placeholder="n" /></Text> },
    );
    round_trip(
        ids.0.clone(),
        ids.1.clone(),
        |id: Signal<String>| view! { <Column><b id={move || id.get()}>"b " <input placeholder="n" /></b></Column> },
    );
}

/// A text that takes over the node of one gone with its id: the controls of the one that went go
/// with it, its own are listed.
#[test]
fn a_text_taking_over_a_node_drops_the_controls_that_went() {
    let view = |on: Signal<bool>| {
        view! {
            <Column>{move || if on.get() {
                view! { <Text id="t">"b " <input id="second" placeholder="2" /></Text> }
            } else {
                view! { <Text id="t">"a " <input id="first" placeholder="1" /> <input placeholder="3" /></Text> }
            }}</Column>
        }
    };
    let (mut app, on) = live(false, view);
    let unnamed = app.document()["root"]["children"][0]["children"][0]["children"][1]["id"]
        .as_str()
        .expect("the second control")
        .to_string();
    on.set(true);
    app.advance(Duration::ZERO);
    assert!(app.node("t").is_some() && app.node("second").is_some());
    assert!(
        app.node("first").is_none() && app.node(&unnamed).is_none(),
        "the controls that went are no nodes"
    );
    same_as_fresh(app, move || view(signal(true)));
    // The control's id taken by the new text's control: a node of its own all the same.
    round_trip(false, true, |on: Signal<bool>| {
        view! {
            <Column>{move || if on.get() {
                view! { <Text id="t">"b " <input id="field" placeholder="2" /></Text> }
            } else {
                view! { <Text id="t">"a " <input id="field" placeholder="1" /></Text> }
            }}</Column>
        }
    });
}

/// The CPU cycles this thread has run (Windows; elsewhere nanoseconds of wall time): what a
/// measurement costs, whatever else the machine runs beside it.
fn cycles() -> u64 {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
        }
        let mut cycles = 0;
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles
    }
    #[cfg(not(windows))]
    {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_nanos() as u64
    }
}

/// The bytes of the blocks the allocator (tarve_native's mimalloc) holds, sizes rounded up to its
/// size classes: the whole heap, as a thread's own leaves out its large blocks (read it with the
/// other threads idle).
fn held() -> isize {
    heap().0
}

/// `held`'s bytes and the blocks they are in (the allocations held).
fn heap() -> (isize, isize) {
    use std::ffi::c_void;
    type Visit =
        unsafe extern "C" fn(*const c_void, *const c_void, *mut c_void, usize, *mut c_void) -> bool;
    unsafe extern "C" {
        fn mi_heap_main() -> *mut c_void;
        fn mi_heap_visit_blocks(
            heap: *const c_void,
            visit_blocks: bool,
            visitor: Visit,
            arg: *mut c_void,
        ) -> bool;
    }
    // Called for each area (no block) and each block in it.
    unsafe extern "C" fn add(
        _: *const c_void,
        _: *const c_void,
        block: *mut c_void,
        size: usize,
        total: *mut c_void,
    ) -> bool {
        if !block.is_null() {
            let total = unsafe { &mut *total.cast::<(usize, usize)>() };
            total.0 += size;
            total.1 += 1;
        }
        true
    }
    let mut total = (0usize, 0usize);
    unsafe { mi_heap_visit_blocks(mi_heap_main(), true, add, (&raw mut total).cast()) };
    (total.0 as isize, total.1 as isize)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

const ROWS: usize = 2000;

/// Mounting `view` (median of 21: wall time and thread cycles), the elements it compiled and the
/// size of the first document.
fn mount_cost<V: View + 'static>(name: &str, view: fn() -> V) {
    let (mut times, mut spent) = (Vec::new(), Vec::new());
    let (mut compiled, mut bytes) = (0, 0);
    for round in 0..21 {
        dom::with(|dom| dom.compiled = 0);
        let (start, before) = (Instant::now(), cycles());
        let mut app = Headless::new(view, None);
        spent.push((cycles() - before) as f64 / 1e3);
        times.push(start.elapsed().as_secs_f64() * 1e6);
        compiled = dom::with(|dom| std::mem::take(&mut dom.compiled));
        if round == 0 {
            bytes = app.document().to_string().len();
        }
        drop(app);
    }
    println!(
        "{name}: mount {:.0} us, {:.0} kcycles, {compiled} compiled, first document {bytes} B",
        median(times),
        median(spent)
    );
}

/// One signal changing `ROWS` texts (median of 30: wall time and thread cycles): the flush and what
/// it sends.
fn update_cost<V: View + 'static>(name: &str, view: fn(Signal<i32>) -> V) {
    let slot: std::rc::Rc<std::cell::Cell<Option<Signal<i32>>>> = std::rc::Rc::default();
    let shared = slot.clone();
    let mut app = Headless::new(
        move || {
            let count = signal(0);
            shared.set(Some(count));
            view(count)
        },
        None,
    );
    let _ = app.commands();
    let count = slot.get().expect("the view ran");
    let (mut times, mut spent, mut sent) = (Vec::new(), Vec::new(), 0);
    for n in 1..31 {
        dom::with(|dom| dom.compiled = 0);
        let (start, before) = (Instant::now(), cycles());
        count.set(n);
        app.advance(Duration::ZERO);
        let commands = app.commands();
        spent.push((cycles() - before) as f64 / 1e3);
        times.push(start.elapsed().as_secs_f64() * 1e6);
        sent = format!("{commands:?}").len();
    }
    let compiled = dom::with(|dom| std::mem::take(&mut dom.compiled));
    println!(
        "{name}: update {:.0} us, {:.0} kcycles, {compiled} compiled, {sent} B of commands",
        median(times),
        median(spent)
    );
}

#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib text_cost --config profile.dev.package.tarve.opt-level=3 -- --ignored --nocapture"]
fn text_cost() {
    println!(
        "Compiled: {} B",
        std::mem::size_of::<crate::dom::Compiled>()
    );
    for _ in 0..3 {
        mount_cost(
            "plain fixed text",
            || view! { <Column>{(0..ROWS).map(|_| view! { <Text>"fixed text"</Text> }).collect::<Vec<_>>()}</Column> },
        );
        mount_cost(
            "fixed text with runs",
            || view! { <Column>{(0..ROWS).map(|_| view! { <Text>"a " <b>"bold"</b> " c"</Text> }).collect::<Vec<_>>()}</Column> },
        );
        update_cost(
            "plain text bound",
            |count| view! { <Column>{(0..ROWS).map(move |i| view! { <Text>{move || count.get() + i as i32}</Text> }).collect::<Vec<_>>()}</Column> },
        );
        update_cost(
            "text with runs bound",
            |count| view! { <Column>{(0..ROWS).map(move |i| view! { <Text>{move || count.get() + i as i32} " " <b>"bold"</b></Text> }).collect::<Vec<_>>()}</Column> },
        );
    }
}

// A row as `tarve::record!` writes it (which this crate's own modules cannot name): the options
// type's setters go unused here.
#[allow(dead_code)]
mod bench_row {
    crate::options! {
        #[derive(Clone, Debug, PartialEq)]
        pub struct BenchRow { pub id: f64, pub name: String }
    }
}
use bench_row::BenchRow;

impl crate::components::Record for BenchRow {
    fn field(&self, key: &str) -> crate::components::CellValue<'_> {
        match key {
            "id" => self.id.into(),
            "name" => (&self.name).into(),
            _ => crate::components::CellValue::None,
        }
    }
}

impl crate::__private::HasField<{ crate::__private::key("name") }> for BenchRow {
    type Value = String;
    fn get(&self) -> &String {
        &self.name
    }
}

thread_local! {
    /// Rows a list rendered (its row callback ran): work, not time.
    static RENDERED: Cell<usize> = const { Cell::new(0) };
}

fn rendered(name: String) -> String {
    RENDERED.with(|rendered| rendered.set(rendered.get() + 1));
    name
}

/// `count` rows, and the changes measured on them: one row's data, one appended, one removed from
/// the middle, all reversed, all gone, every row's data.
fn row_changes(count: usize) -> (Vec<BenchRow>, Vec<(&'static str, Vec<BenchRow>)>) {
    let rows: Vec<BenchRow> = (0..count)
        .map(|id| BenchRow {
            id: id as f64,
            name: format!("Person {id}"),
        })
        .collect();
    let mut one = rows.clone();
    one[count / 2].name.push('!');
    let mut append = rows.clone();
    append.push(BenchRow {
        id: count as f64,
        name: "new".into(),
    });
    let mut remove = rows.clone();
    remove.remove(count / 2);
    let reverse: Vec<BenchRow> = rows.iter().rev().cloned().collect();
    let all: Vec<BenchRow> = rows
        .iter()
        .cloned()
        .map(|mut row| {
            row.name.push('!');
            row
        })
        .collect();
    (
        rows.clone(),
        vec![
            ("one", one),
            ("append", append),
            ("remove", remove),
            ("reverse", reverse),
            ("clear", Vec::new()),
            ("all", all),
        ],
    )
}

type RowsView = fn(Signal<Vec<BenchRow>>) -> Node;

fn name_column() -> Vec<TableColumn<BenchRow>> {
    vec![
        TableColumn::new("name", "Name")
            .render(|row: &BenchRow, _| view! { <Text>{rendered(row.name.clone())}</Text> }),
    ]
}

/// The lists measured, each showing every row's name.
fn row_views() -> [(&'static str, RowsView); 8] {
    [
        ("For", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Text>{rendered(row.name)}</Text> }}</For></Column> }.into_node()
        }),
        ("List", |rows| {
            view! { <List<BenchRow> items={move || rows.get()} keyForItem={|row: &BenchRow, _| row.id} renderItem={|row: BenchRow, _| view! { <Text>{rendered(row.name)}</Text> }} /> }.into_node()
        }),
        ("List |item, index|", |rows| {
            view! { <List<BenchRow> items={move || rows.get()} keyForItem={|row: &BenchRow, _| row.id} renderItem={|row: BenchRow, index| view! { <Text>{rendered(format!("{index}. {}", row.name))}</Text> }} /> }.into_node()
        }),
        ("VirtualList", |rows| {
            view! { <VirtualList<BenchRow> items={move || rows.get()} itemHeight={24} height={600} keyForItem={|row: &BenchRow, _| row.id} renderItem={|row: BenchRow, _| view! { <Text>{rendered(row.name)}</Text> }} /> }.into_node()
        }),
        ("DataGrid", |rows| {
            view! { <DataGrid<BenchRow> rows={rows} rowKey={|row: &BenchRow, _| row.id} height={600} columns={[{ key: "name", header: "Name" }]} /> }.into_node()
        }),
        ("Table", |rows| {
            view! { <Table<BenchRow> data={move || rows.get()} rowKey={|row: &BenchRow, _| row.id} columns={name_column()} /> }.into_node()
        }),
        ("TreeView", |rows| {
            let nodes = computed(move || {
                rows.with(|rows| {
                    rows.iter()
                        .map(|row| {
                            crate::components::TreeNode::<()>::new(
                                format!("n{}", row.id),
                                row.name.clone(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
            });
            view! { <TreeView<()> nodes={nodes} /> }.into_node()
        }),
        ("keyed region", |rows| {
            view! { <Column>{move || rows.get().into_iter().map(|row| view! { <Row key={row.id as u64}><Text>{rendered(row.name)}</Text></Row> }).collect::<Vec<_>>()}</Column> }.into_node()
        }),
    ]
}

/// What a row of `view` holds, mounted with `rows` on a thread of its own (an arena and runtime of
/// its own; the test window's tree let go): elements (of a kind, texts, fragments), reactive nodes
/// (owners, signals, computeds, effects) and bytes, the arenas' unused slots left out.
fn row_anatomy(view: RowsView, rows: Vec<BenchRow>) -> ([f64; 3], [f64; 4], f64) {
    std::thread::spawn(move || {
        let count = rows.len() as f64;
        let rows = signal(rows);
        let held_now = || {
            let ((elements, dom_slack), (nodes, node_slack)) =
                (dom::with(|dom| dom.kinds()), crate::reactive::live_kinds());
            (
                elements,
                nodes,
                held() - dom_slack as isize - node_slack as isize,
            )
        };
        let before = held_now();
        let mut app = Headless::new(move || view(rows), None);
        app.forget_window();
        let after = held_now();
        let elements = std::array::from_fn(|i| (after.0[i] as f64 - before.0[i] as f64) / count);
        let nodes = std::array::from_fn(|i| (after.1[i] as f64 - before.1[i] as f64) / count);
        let bytes = (after.2 - before.2) as f64 / count;
        drop(app);
        (elements, nodes, bytes)
    })
    .join()
    .expect("the mount runs")
}

/// Lists whose rows are a component's items, each showing every row's name: open popups, and a
/// DataGrid tall enough to mount every row.
fn item_views() -> [(&'static str, RowsView); 5] {
    use crate::components::{ComboboxOption, DropdownMenuItem, SelectOption};
    [
        ("Select", |rows| {
            view! { <Select id="s" open={true} options={move || rows.with(|rows| rows.iter().map(|row| SelectOption::new(format!("v{}", row.id), row.name.clone())).collect::<Vec<_>>())} /> }.into_node()
        }),
        ("Combobox", |rows| {
            view! { <Combobox id="c" open={true} options={move || rows.with(|rows| rows.iter().map(|row| ComboboxOption::new(format!("v{}", row.id), row.name.clone())).collect::<Vec<_>>())} /> }.into_node()
        }),
        ("DropdownMenu", |rows| {
            view! { <DropdownMenu id="d" open={true} trigger={<Button>"Menu"</Button>} items={move || rows.with(|rows| rows.iter().map(|row| DropdownMenuItem::new(format!("v{}", row.id), row.name.clone())).collect::<Vec<_>>())} /> }.into_node()
        }),
        ("DataTable", |rows| {
            view! { <DataTable<BenchRow> data={move || rows.get()} rowKey={|row: &BenchRow, _| row.id} columns={name_column()} /> }.into_node()
        }),
        ("DataGrid all", |rows| {
            view! { <DataGrid<BenchRow> rows={rows} rowKey={|row: &BenchRow, _| row.id} height={1.0e7} columns={[{ key: "name", header: "Name" }]} /> }.into_node()
        }),
    ]
}

/// What a row of each list holds (`row_anatomy`) at `ROWS_HELD` rows (2000 without), the views
/// `ROWS_VIEWS` names (all without).
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib rows_held --config profile.dev.package.tarve.opt-level=3 -- --ignored --nocapture --test-threads=1"]
fn rows_held() {
    let count = std::env::var("ROWS_HELD")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(2000);
    let only = std::env::var("ROWS_VIEWS").ok();
    println!();
    for (name, view) in row_views().into_iter().chain(item_views()) {
        if only
            .as_ref()
            .is_some_and(|only| !only.split(',').any(|one| one == name))
        {
            continue;
        }
        let (elements, nodes, bytes) = row_anatomy(view, row_changes(count).0);
        println!(
            "{name:<14} {count}: a row: {bytes:.0} bytes, {:.1} elements ({:.1} of a kind, {:.1} texts, {:.1} fragments), {:.1} reactive nodes ({:.1} owners, {:.1} signals, {:.1} computeds, {:.1} effects)",
            elements.iter().sum::<f64>(),
            elements[0],
            elements[1],
            elements[2],
            nodes.iter().sum::<f64>(),
            nodes[0],
            nodes[1],
            nodes[2],
            nodes[3]
        );
    }
}

/// Plain elements, one per row, and `<For>`'s rows: what each keeps.
fn element_views() -> [(&'static str, RowsView); 7] {
    [
        ("div", |rows| {
            view! { <div>{(0..rows.with_untracked(Vec::len)).map(|_| view! { <div /> }).collect::<Vec<_>>()}</div> }.into_node()
        }),
        ("div style", |rows| {
            view! { <div>{(0..rows.with_untracked(Vec::len)).map(|_| view! { <div style="padding: 4px" /> }).collect::<Vec<_>>()}</div> }.into_node()
        }),
        ("div class", |rows| {
            view! { <div>{(0..rows.with_untracked(Vec::len)).map(|_| view! { <div class="p-1" /> }).collect::<Vec<_>>()}</div> }.into_node()
        }),
        ("div onClick", |rows| {
            view! { <div>{(0..rows.with_untracked(Vec::len)).map(|_| view! { <div onClick={|_| ()} /> }).collect::<Vec<_>>()}</div> }.into_node()
        }),
        ("Text \"x\"", |rows| {
            view! { <div>{(0..rows.with_untracked(Vec::len)).map(|_| view! { <Text>"x"</Text> }).collect::<Vec<_>>()}</div> }.into_node()
        }),
        ("Text name", |rows| {
            view! { <div>{rows.get_untracked().into_iter().map(|row| view! { <Text>{row.name}</Text> }).collect::<Vec<_>>()}</div> }.into_node()
        }),
        ("For Text", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Text>{row.name}</Text> }}</For></Column> }.into_node()
        }),
    ]
}

/// Every live element keeps one `Compiled` and one arena slot: neither grows unnoticed.
#[test]
fn element_sizes() {
    assert_eq!(std::mem::size_of::<crate::dom::Compiled>(), 128);
    assert_eq!(std::mem::size_of::<crate::dom::El>(), 112);
    assert_eq!(std::mem::size_of::<crate::dom::Rare>(), 80);
}

/// What one plain element keeps, by part, at `ROWS_HELD` rows (10 000 without): the heap a row holds
/// (`row_anatomy`), the parts the arena's elements keep (`Dom::anatomy`), and the rest.
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib element_anatomy --config profile.dev.package.tarve.opt-level=3 -- --ignored --nocapture --test-threads=1"]
fn element_anatomy() {
    use std::mem::size_of;
    println!();
    println!(
        "sizes: El {} B, Slot {}, Compiled {}, Style {}, attribute {}, handler {}, Key {}, Rc<Font> {}",
        size_of::<crate::dom::El>(),
        size_of::<crate::dom::El>() + 8,
        size_of::<crate::dom::Compiled>(),
        size_of::<Style>(),
        size_of::<(&crate::dom::attr::AttrDef, crate::dom::attr::AttrValue)>(),
        size_of::<(&str, crate::event::Handler)>(),
        size_of::<crate::dom::Key>(),
        size_of::<Rc<crate::compile::Font>>()
    );
    let count = std::env::var("ROWS_HELD")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(10_000);
    for (name, view) in element_views() {
        let rows = row_changes(count).0;
        let (elements, nodes, bytes, parts) = std::thread::spawn(move || {
            let n = rows.len() as f64;
            let rows = signal(rows);
            let held_now = || {
                let ((elements, dom_slack), (nodes, node_slack)) =
                    (dom::with(|dom| dom.kinds()), crate::reactive::live_kinds());
                (
                    elements,
                    nodes,
                    held() - dom_slack as isize - node_slack as isize,
                    dom::with(|dom| dom.anatomy()),
                )
            };
            let before = held_now();
            let mut app = Headless::new(move || view(rows), None);
            app.forget_window();
            let after = held_now();
            let elements =
                (after.0.iter().sum::<usize>() as f64 - before.0.iter().sum::<usize>() as f64) / n;
            let nodes =
                (after.1.iter().sum::<usize>() as f64 - before.1.iter().sum::<usize>() as f64) / n;
            let parts: Vec<(&'static str, f64)> = after
                .3
                .iter()
                .zip(&before.3)
                .map(|((name, now), (_, then))| (*name, (*now as f64 - *then as f64) / n))
                .collect();
            let bytes = (after.2 - before.2) as f64 / n;
            drop(app);
            (elements, nodes, bytes, parts)
        })
        .join()
        .expect("the mount runs");
        let counted: f64 = parts.iter().map(|(_, bytes)| bytes).sum();
        println!(
            "{name:<12} a row: {bytes:.0} B, {elements:.1} elements, {nodes:.1} reactive nodes"
        );
        for (part, bytes) in parts.iter().filter(|(_, bytes)| bytes.abs() >= 0.5) {
            println!("    {bytes:>7.1} B  {part}");
        }
        println!(
            "    {:>7.1} B  rest (owners, row records, maps, closures, shared styles)",
            bytes - counted
        );
    }
}

/// Rows of components that take input, one per row.
fn control_views() -> [(&'static str, RowsView); 4] {
    [
        ("Button", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Button onClick={|_| ()}>{row.name}</Button> }}</For></Column> }.into_node()
        }),
        ("Pressable", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Pressable onClick={|_| ()}><Text>{row.name}</Text></Pressable> }}</For></Column> }.into_node()
        }),
        ("Input", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Input value={row.name} /> }}</For></Column> }.into_node()
        }),
        ("Checkbox", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Checkbox label={row.name} /> }}</For></Column> }.into_node()
        }),
    ]
}

/// What share of each list's and control's elements set the fields few elements set
/// (`Dom::rare_fields`), per row, at `ROWS_HELD` rows (2000 without).
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib rare_share -- --ignored --nocapture --test-threads=1"]
fn rare_share() {
    let count = std::env::var("ROWS_HELD")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(2000);
    println!(
        "\nper row: elements | handlers, id, owner, any of the three, owner alone, handlers or id | attributes, classes, layers"
    );
    for (name, view) in row_views()
        .into_iter()
        .chain(item_views())
        .chain(control_views())
        .chain(element_views())
    {
        let rows = row_changes(count).0;
        let counts = std::thread::spawn(move || {
            let rows = signal(rows);
            let before = dom::with(|dom| dom.rare_fields());
            let mut app = Headless::new(move || view(rows), None);
            app.forget_window();
            let after = dom::with(|dom| dom.rare_fields());
            drop(app);
            std::array::from_fn::<f64, 10, _>(|i| {
                (after[i] as f64 - before[i] as f64) / count as f64
            })
        })
        .join()
        .expect("the mount runs");
        let share = |i: usize| 100.0 * counts[i] / counts[0];
        println!(
            "{name:<18} {:>5.2} | {:>5.1}% {:>5.1}% {:>5.1}% {:>5.1}% {:>5.1}% {:>5.1}% | {:>5.1}% {:>5.1}% {:>5.1}%",
            counts[0],
            share(1),
            share(2),
            share(3),
            share(4),
            share(5),
            share(6),
            share(7),
            share(8),
            share(9)
        );
    }
}

/// How many handlers and attributes the elements of each list's and control's rows hold
/// (`Dom::list_lengths`), per row, at `ROWS_HELD` rows (2000 without).
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib list_lengths -- --ignored --nocapture --test-threads=1"]
fn list_lengths() {
    let count = std::env::var("ROWS_HELD")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(2000);
    println!(
        "\nper row: elements holding 1, 2, 3, 4, 5-7, 8+ handlers | 1, 2, 3, 4, 5-7, 8+ attributes"
    );
    for (name, view) in row_views()
        .into_iter()
        .chain(item_views())
        .chain(control_views())
        .chain(element_views())
    {
        let rows = row_changes(count).0;
        let (handlers, attrs) = std::thread::spawn(move || {
            let rows = signal(rows);
            let before = dom::with(|dom| dom.list_lengths());
            let mut app = Headless::new(move || view(rows), None);
            app.forget_window();
            let after = dom::with(|dom| dom.list_lengths());
            drop(app);
            let per = |a: [usize; 9], b: [usize; 9]| -> [f64; 6] {
                let at = |i: usize| (a[i] as f64 - b[i] as f64) / count as f64;
                [at(1), at(2), at(3), at(4), at(5) + at(6) + at(7), at(8)]
            };
            (per(after.0, before.0), per(after.1, before.1))
        })
        .join()
        .expect("the mount runs");
        let show = |values: [f64; 6]| {
            values
                .iter()
                .map(|value| format!("{value:>5.2}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        println!("{name:<18} {} | {}", show(handlers), show(attrs));
    }
}

/// A DataGrid of 10 000 rows showing about 40 (40 rows tall, no overscan): what one scroll step
/// of a row and one mounted row's changed data cost (median of 30 each: wall time, thread cycles,
/// elements compiled), and the reactive nodes and elements it holds.
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib grid_steps --config profile.dev.package.tarve.opt-level=3 -- --ignored --nocapture"]
fn grid_steps() {
    const ROW: f64 = 36.0;
    let rows = signal(row_changes(10_000).0);
    let offset = signal(0.0);
    let mut app = Headless::new(
        move || {
            view! {
                <DataGrid<BenchRow> rows={rows} rowKey={|row: &BenchRow, _| row.id} height={40.0 * ROW} rowHeight={ROW} overscan={0}
                    offset={move || offset.get()} columns={[{ key: "name", header: "Name" }]} />
            }
        },
        None,
    );
    let _ = app.commands();
    let (elements, nodes) = (
        dom::with(|dom| dom.kinds()).0.iter().sum::<usize>(),
        crate::reactive::live_kinds().0.iter().sum::<usize>(),
    );
    println!("\nDataGrid 10000 rows, 40 shown: {elements} elements, {nodes} reactive nodes");
    let mut measure = |name: &str, step: &mut dyn FnMut(usize)| {
        let (mut times, mut spent, mut compiled) = (Vec::new(), Vec::new(), 0);
        for n in 1..31 {
            dom::with(|dom| dom.compiled = 0);
            let (start, before) = (Instant::now(), cycles());
            step(n);
            app.commit();
            spent.push((cycles() - before) as f64 / 1e3);
            times.push(start.elapsed().as_secs_f64() * 1e6);
            compiled = dom::with(|dom| std::mem::take(&mut dom.compiled));
            let _ = app.commands();
        }
        println!(
            "  {name}: {:.0} us, {:.0} kcycles, {compiled} compiled",
            median(times),
            median(spent)
        );
    };
    measure("scroll a row", &mut |n| offset.set(n as f64 * ROW));
    measure("one row changed", &mut |n| {
        rows.update(|rows| rows[35 + n % 20].name.push('!'))
    });
}

/// The reactive nodes `view` holds mounted with `count` rows, on a thread of its own.
fn reactive_nodes(view: RowsView, count: usize) -> usize {
    std::thread::spawn(move || {
        let rows = signal(row_changes(count).0);
        let mut app = Headless::new(move || view(rows), None);
        app.forget_window();
        let nodes = crate::reactive::live_kinds().0.iter().sum();
        drop(app);
        nodes
    })
    .join()
    .expect("the mount runs")
}

/// A row of List, Table or TreeView holds one reactive node, its owner (under which it is built
/// again when its item changes): no signal, effect or region of its own. A `<For>` row of fixed
/// markup keeps none.
#[test]
fn a_component_row_holds_only_its_owner() {
    let per_row = |view: RowsView| reactive_nodes(view, 200) - reactive_nodes(view, 100);
    let views = row_views();
    let of = |name: &str| {
        views
            .iter()
            .find(|(named, _)| *named == name)
            .expect("a view measured")
            .1
    };
    assert_eq!(per_row(of("For")), 0, "For: reactive nodes of 100 rows");
    for name in ["List", "List |item, index|", "Table", "TreeView"] {
        assert_eq!(per_row(of(name)), 100, "{name}: reactive nodes of 100 rows");
    }
}

/// Each list of `view` given rows, then each change of them (median of 3 runs, each on a fresh
/// mount): what the app spends (the effects and the commit, as TSX's render and diff), wall time
/// and thread cycles, then what the test window spends applying the commands; rows rendered and
/// elements compiled. Then what a row holds (`row_anatomy`).
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib rows_cost --config profile.dev.package.tarve.opt-level=3 -- --ignored --nocapture (ROWS_SIZES=1000,10000 ROWS_VIEWS=List,For)"]
fn rows_cost() {
    let sizes: Vec<usize> = std::env::var("ROWS_SIZES")
        .ok()
        .map(|s| s.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or(vec![1000, 2000, 5000, 10000]);
    let only = std::env::var("ROWS_VIEWS").ok();
    println!();
    for (name, view) in row_views() {
        if only
            .as_ref()
            .is_some_and(|only| !only.split(',').any(|one| one == name))
        {
            continue;
        }
        for &count in &sizes {
            let (first, changes) = row_changes(count);
            let (mut mounts, mut with_harness) = (Vec::new(), Vec::new());
            let mut line = String::new();
            for (change, next) in changes {
                let (mut times, mut spent, mut applied, mut work) =
                    (Vec::new(), Vec::new(), Vec::new(), (0, 0));
                for _ in 0..3 {
                    let rows = signal(first.clone());
                    let start = Instant::now();
                    let mut app = Headless::new(move || view(rows), None);
                    let _ = app.commands();
                    mounts.push(crate::testing::START_MS.with(Cell::get));
                    with_harness.push(start.elapsed().as_secs_f64() * 1e3);
                    let next = next.clone();
                    RENDERED.with(|rendered| rendered.set(0));
                    dom::with(|dom| dom.compiled = 0);
                    let (start, before) = (Instant::now(), cycles());
                    rows.update(move |rows| *rows = next);
                    app.commit();
                    spent.push((cycles() - before) as f64 / 1e6);
                    times.push(start.elapsed().as_secs_f64() * 1e3);
                    let start = Instant::now();
                    let _ = app.commands();
                    applied.push(start.elapsed().as_secs_f64() * 1e3);
                    work = (
                        RENDERED.with(Cell::get),
                        dom::with(|dom| std::mem::take(&mut dom.compiled)),
                    );
                    drop(app);
                }
                line.push_str(&format!(
                    "  {change} {:.1} ms {:.0} Mc (+{:.1} ms window; {} rendered, {} compiled)",
                    median(times),
                    median(spent),
                    median(applied),
                    work.0,
                    work.1
                ));
            }
            let (elements, nodes, bytes) = row_anatomy(view, first);
            println!(
                "{name:<12} {count:>6}: mount {:.1} ms (with test tree {:.1}) |{line}\n{:<21}a row: {bytes:.0} bytes, {:.1} elements ({:.1} of a kind, {:.1} texts, {:.1} fragments), {:.1} reactive nodes ({:.1} owners, {:.1} signals, {:.1} computeds, {:.1} effects)",
                median(mounts),
                median(with_harness),
                "",
                elements.iter().sum::<f64>(),
                elements[0],
                elements[1],
                elements[2],
                nodes.iter().sum::<f64>(),
                nodes[0],
                nodes[1],
                nodes[2],
                nodes[3]
            );
        }
    }
}

/// What a row of what `build` mounts holds (`count` rows, on a thread of its own, the test window's
/// tree let go): bytes, the arenas' unused slots left out, and blocks.
fn heap_per_row(count: usize, build: impl FnOnce() -> Node + Send + 'static) -> (f64, f64) {
    std::thread::spawn(move || {
        let held_now = || {
            let ((_, dom_slack), (_, node_slack)) =
                (dom::with(|dom| dom.kinds()), crate::reactive::live_kinds());
            let (bytes, blocks) = heap();
            (bytes - dom_slack as isize - node_slack as isize, blocks)
        };
        let before = held_now();
        let mut app = Headless::new(build, None);
        app.forget_window();
        let after = held_now();
        drop(app);
        (
            (after.0 - before.0) as f64 / count as f64,
            (after.1 - before.1) as f64 / count as f64,
        )
    })
    .join()
    .expect("the mount runs")
}

const SLOT_ROWS: usize = 2000;

/// Plain rows of several `{…}` children each.
fn slot_rows() -> Node {
    view! { <Column>{(0..SLOT_ROWS).map(|i| view! { <Row>{i}{"a"}<Text>{i % 7}</Text>{i * 2}</Row> }).collect::<Vec<_>>()}</Column> }.into_node()
}

/// The same rows built by a region whose runs change one of them (`run`).
fn slot_region(runs: Signal<u32>) -> Node {
    view! { <Column>{move || {
        let run = runs.get() as usize;
        (0..SLOT_ROWS).map(|i| view! { <Row>{i}{"a"}<Text>{i % 7}</Text>{if i == 25 { i + run } else { i * 2 }}</Row> }).collect::<Vec<_>>()
    }}</Column> }
    .into_node()
}

/// What `{…}` children cost: plain rows of several mounted outside and inside a region (median of
/// 21: wall time, thread cycles), the region's rerun with one row changed (median of 31), and the
/// bytes and blocks a row holds there and in `<For>`, List and a keyed region.
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib slot_cost --config profile.dev.package.tarve.opt-level=3 -- --ignored --nocapture --test-threads=1"]
fn slot_cost() {
    println!();
    mount_cost("slots plain", slot_rows);
    mount_cost("slots region", || slot_region(signal(0)));
    let tick: Rc<Cell<Option<Signal<u32>>>> = Rc::new(Cell::new(None));
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            slot_region(runs)
        },
        None,
    );
    let _ = app.commands();
    let runs = tick.get().unwrap();
    let (mut spent, mut times) = (Vec::new(), Vec::new());
    for run in 1..=31 {
        let (start, before) = (Instant::now(), cycles());
        runs.set(run);
        app.commit();
        spent.push((cycles() - before) as f64 / 1e3);
        times.push(start.elapsed().as_secs_f64() * 1e6);
        let _ = app.commands();
    }
    drop(app);
    println!(
        "slots region rerun: {:.0} us, {:.0} kcycles",
        median(times),
        median(spent)
    );
    let (bytes, blocks) = heap_per_row(SLOT_ROWS, slot_rows);
    println!("heap slots plain: {bytes:.1} B/row, {blocks:.2} blocks/row");
    let (bytes, blocks) = heap_per_row(SLOT_ROWS, || slot_region(signal(0)));
    println!("heap slots region: {bytes:.1} B/row, {blocks:.2} blocks/row");
    for (name, view) in row_views() {
        if !["For", "List", "keyed region"].contains(&name) {
            continue;
        }
        let rows = row_changes(SLOT_ROWS).0;
        let (bytes, blocks) = heap_per_row(SLOT_ROWS, move || view(signal(rows)));
        println!("heap {name}: {bytes:.1} B/row, {blocks:.2} blocks/row");
    }
}

/// What a row of a `<For>` whose rows build again when their item changes (`children`) holds more
/// than one whose rows never do (`kept_children`): the item it keeps, for a `u32` and a small struct.
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib for_item_cost -- --ignored --nocapture --test-threads=1"]
fn for_item_cost() {
    use crate::control::For;
    const N: usize = 10_000;
    let u32_kept = heap_per_row(N, || {
        let items = signal((0..N as u32).collect::<Vec<_>>());
        let list = crate::props::create(For, move |p| {
            p.each(move || items.get())
                .key(|i: &u32| *i)
                .kept_children(|i: u32| view! { <Text>{i}</Text> })
        });
        view! { <Column>{list}</Column> }.into_node()
    });
    let u32_rebuilt = heap_per_row(N, || {
        let items = signal((0..N as u32).collect::<Vec<_>>());
        let list = crate::props::create(For, move |p| {
            p.each(move || items.get())
                .key(|i: &u32| *i)
                .children(|i: u32| view! { <Text>{i}</Text> })
        });
        view! { <Column>{list}</Column> }.into_node()
    });
    let row_kept = heap_per_row(N, || {
        let rows = signal(row_changes(N).0);
        let list = crate::props::create(For, move |p| {
            p.each(move || rows.get())
                .key(|row: &BenchRow| row.id as u64)
                .kept_children(|row: BenchRow| view! { <Text>{row.name}</Text> })
        });
        view! { <Column>{list}</Column> }.into_node()
    });
    let row_rebuilt = heap_per_row(N, || {
        let rows = signal(row_changes(N).0);
        let list = crate::props::create(For, move |p| {
            p.each(move || rows.get())
                .key(|row: &BenchRow| row.id as u64)
                .children(|row: BenchRow| view! { <Text>{row.name}</Text> })
        });
        view! { <Column>{list}</Column> }.into_node()
    });
    println!(
        "\nFor u32: {:.1} B a row kept, {:.1} rebuilt ({:+.1}, {:+.2} blocks); BenchRow ({} B): {:.1} kept, {:.1} rebuilt ({:+.1}, {:+.2} blocks)",
        u32_kept.0,
        u32_rebuilt.0,
        u32_rebuilt.0 - u32_kept.0,
        u32_rebuilt.1 - u32_kept.1,
        std::mem::size_of::<BenchRow>(),
        row_kept.0,
        row_rebuilt.0,
        row_rebuilt.0 - row_kept.0,
        row_rebuilt.1 - row_kept.1
    );
}

/// The id and value of the first input under `node` (document order).
fn first_input(node: &serde_json::Value) -> Option<(String, String)> {
    if node["kind"] == "input" {
        return Some((
            node["id"].as_str()?.to_string(),
            node["value"].as_str().unwrap_or_default().to_string(),
        ));
    }
    node["children"].as_array()?.iter().find_map(first_input)
}

/// What typing into the first input of `view` does to its native node, when the row it is in edits
/// its own item on each keystroke (`<List items={todos} renderItem={move |todo| <Input
/// value={todo.text.clone()} onChange={…}/>}/>`). `Ok` when the node stays (same id, neither
/// removed nor created again) and shows what was typed, else what happened.
fn typing_keeps_the_input(
    view: impl FnOnce(Signal<Vec<BenchRow>>) -> Node + 'static,
) -> Result<(), String> {
    use tarve_native::host::{TextValue, TreeMutation};
    let todos = signal(
        (0..3)
            .map(|id| BenchRow {
                id: f64::from(id),
                name: format!("todo {id}"),
            })
            .collect::<Vec<_>>(),
    );
    let mut app = Headless::new(move || view(todos), None);
    let (before, _) = first_input(&app.document()["root"]).ok_or("no input")?;
    let _ = app.commands();
    app.send(
        Event::Change(TextValue {
            id: before.clone(),
            value: "todo 0!".into(),
            edits: None,
        }),
        false,
    );
    let shown = todos.with(|todos| todos[0].name.clone());
    if shown != "todo 0!" {
        return Err(format!("the item did not change: {shown:?}"));
    }
    let mut removed = Vec::new();
    let mut created = 0;
    for command in app.commands() {
        match command {
            Command::Mutate { mutations } => {
                for mutation in mutations {
                    match mutation {
                        TreeMutation::Remove { id } => removed.push(id),
                        TreeMutation::Create { .. } => created += 1,
                        _ => {}
                    }
                }
            }
            Command::Update { .. } => return Err("the window's tree went whole".into()),
            _ => {}
        }
    }
    let (after, value) = first_input(&app.document()["root"]).ok_or("no input after")?;
    match (
        after == before,
        removed.contains(&before),
        value == "todo 0!",
    ) {
        (true, false, true) => Ok(()),
        (true, false, false) => Err(format!("input {before} stayed but shows {value:?}")),
        _ => Err(format!(
            "input {before} became {after} showing {value:?} ({created} created, removed {removed:?})"
        )),
    }
}

/// A row that edits its own item keeps its input's native node (focus, caret, selection, IME
/// composition), as TSX's keyed re-render does: in `<For>`, List, VirtualList, Overflow and a region.
#[test]
fn typing_into_a_row_that_edits_its_item_keeps_the_input() {
    let rename = |todos: Signal<Vec<BenchRow>>| {
        move |id: f64, name: String| {
            todos.update(|todos| {
                if let Some(todo) = todos.iter_mut().find(|todo| todo.id == id) {
                    todo.name = name;
                }
            });
        }
    };
    type Case = (&'static str, Box<dyn FnOnce(Signal<Vec<BenchRow>>) -> Node>);
    let cases: Vec<Case> = vec![
        (
            "List |todo, index|",
            Box::new(move |todos| {
                let rename = rename(todos);
                view! { <List<BenchRow> items={move || todos.get()} keyForItem={|todo: &BenchRow, _| todo.id} renderItem={move |todo: BenchRow, _| {
                view! { <Input value={todo.name.clone()} onChange={move |name: String| rename(todo.id, name)} /> }
            }} /> }
            .into_node()
            }),
        ),
        (
            "List |todo|",
            Box::new(move |todos| {
                let rename = rename(todos);
                view! { <List<BenchRow> items={move || todos.get()} keyForItem={|todo: &BenchRow, _| todo.id} renderItem={move |todo: BenchRow| {
                view! { <Input value={todo.name.clone()} onChange={move |name: String| rename(todo.id, name)} /> }
            }} /> }
            .into_node()
            }),
        ),
        (
            "For",
            Box::new(move |todos| {
                let rename = rename(todos);
                view! { <Column><For each={move || todos.get()} key={|todo: &BenchRow| todo.id as u64}>{move |todo: BenchRow| {
                view! { <Input value={todo.name.clone()} onChange={move |name: String| rename(todo.id, name)} /> }
            }}</For></Column> }
            .into_node()
            }),
        ),
        (
            "VirtualList",
            Box::new(move |todos| {
                let rename = rename(todos);
                view! { <VirtualList<BenchRow> items={move || todos.get()} itemHeight={32} height={200} keyForItem={|todo: &BenchRow, _| todo.id} renderItem={move |todo: BenchRow, _| {
                view! { <Input value={todo.name.clone()} onChange={move |name: String| rename(todo.id, name)} /> }
            }} /> }
            .into_node()
            }),
        ),
        (
            "Overflow",
            Box::new(move |todos| {
                let rename = rename(todos);
                view! { <Overflow<BenchRow> items={move || todos.get()} itemKey={|todo: &BenchRow, _| todo.id} renderItem={move |todo: BenchRow, _| {
                view! { <Input value={todo.name.clone()} onChange={move |name: String| rename(todo.id, name)} /> }
            }} /> }
            .into_node()
            }),
        ),
        (
            "region {move || …}",
            Box::new(move |todos| {
                let rename = rename(todos);
                view! { <Column>{move || {
                let todo = todos.with(|todos| todos[0].clone());
                view! { <Input value={todo.name.clone()} onChange={move |name: String| rename(todo.id, name)} /> }
            }}</Column> }
            .into_node()
            }),
        ),
        (
            "keyed region",
            Box::new(move |todos| {
                let rename = rename(todos);
                view! { <Column>{move || todos.get().into_iter().map(|todo| {
                view! { <Row key={todo.id as u64}><Input value={todo.name.clone()} onChange={move |name: String| rename(todo.id, name)} /></Row> }
            }).collect::<Vec<_>>()}</Column> }
            .into_node()
            }),
        ),
    ];
    let mut failed = Vec::new();
    for (name, view) in cases {
        let outcome = typing_keeps_the_input(view);
        println!("{name:<20} {outcome:?}");
        if let Err(error) = outcome {
            failed.push(format!("{name}: {error}"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A region that runs again showing 100 elements (50 rows, each holding a text), one of whose
/// texts changed: what the run and its commit spend (median of 31 reruns on one mount, thread
/// cycles and wall time) and what they send (mutations: created, removed, patched; node sets).
#[test]
#[ignore = "a measurement: cargo test -p tarve --features testing --lib region_rerun_cost --config profile.dev.package.tarve.opt-level=3 -- --ignored --nocapture"]
fn region_rerun_cost() {
    let tick: Rc<Cell<Option<Signal<u32>>>> = Rc::new(Cell::new(None));
    let scene = move |tick: Rc<Cell<Option<Signal<u32>>>>| {
        move || {
            let runs = signal(0u32);
            tick.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                (0..50u32).map(|n| view! { <Row><Text>{if n == 25 { format!("row {n} run {run}") } else { format!("row {n}") }}</Text></Row> }).collect::<Vec<_>>()
            }}</Column> }
        }
    };
    // The first run: a mount of the scene (its region's first run with it).
    let mut mounts = Vec::new();
    for _ in 0..31 {
        let before = cycles();
        let mut app = Headless::new(scene(Rc::new(Cell::new(None))), None);
        mounts.push((cycles() - before) as f64 / 1e3);
        let _ = app.commands();
    }
    let mut app = Headless::new(scene(tick.clone()), None);
    let _ = app.commands();
    let runs = tick.get().unwrap();
    let (mut spent, mut times) = (Vec::new(), Vec::new());
    let mut sent = (0, 0, 0, 0);
    for run in 1..=31 {
        let (start, before) = (Instant::now(), cycles());
        runs.set(run);
        app.commit();
        spent.push((cycles() - before) as f64 / 1e3);
        times.push(start.elapsed().as_secs_f64() * 1e6);
        sent = (0, 0, 0, 0);
        for command in app.commands() {
            match command {
                Command::Mutate { mutations } => {
                    for mutation in mutations {
                        match mutation {
                            tarve_native::host::TreeMutation::Create { .. } => sent.0 += 1,
                            tarve_native::host::TreeMutation::Remove { .. } => sent.1 += 1,
                            tarve_native::host::TreeMutation::Patch { .. } => sent.2 += 1,
                            _ => {}
                        }
                    }
                }
                Command::SetNodes { nodes } => sent.3 += nodes.len(),
                Command::Patch { nodes } => sent.2 += nodes.len(),
                _ => {}
            }
        }
    }
    println!(
        "\nregion of 100 elements: mount {:.1} kcycles; rerun {:.1} kcycles, {:.1} µs, sends {} created, {} removed, {} patched, {} node sets",
        median(mounts),
        median(spent),
        median(times),
        sent.0,
        sent.1,
        sent.2,
        sent.3
    );
}
