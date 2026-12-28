//! Markup of different shapes where Rust wants one type (the arms of an `if` or a `match`, a
//! closure's branches, a component returning one of two `view!` calls) is one `Node`, as TSX
//! takes it, and a region switching between them shows each in turn.
//! `cargo test -p tarve --features testing --test arms`.
#![cfg(feature = "testing")]
#![allow(non_snake_case)]

use serde_json::Value;
use std::time::Duration;
use tarve::prelude::*;
use tarve::testing::Headless;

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

/// A component returning one of two `view!` calls: a fragment or an element.
#[component]
fn Pick(wide: bool) -> impl View {
    if wide {
        view! { <><Text>"a"</Text><Text>"b"</Text></> }
    } else {
        view! { <Text>"c"</Text> }
    }
}

#[test]
fn arms_of_any_shape_follow_a_signal() {
    let state = signal(0);
    let mut app = Headless::new(
        move || {
            view! {
                <div>
                    {move || if state.get() == 0 { <span>"one"</span> } else { <><span>"two"</span><span>"three"</span></> }}
                    {move || match state.get() { 0 => <></>, 1 => <b>"m1"</b>, _ => <><i>"m2"</i><i>"m3"</i></> }}
                    {move || (state.get() == 2).then(|| <><u>"x"</u><u>"y"</u></>)}
                    {move || <Pick wide={state.get() == 1}/>}
                    {move || state.get() == 1 ? <b>"t"</b> : format!("f{}", state.get())}
                </div>
            }
        },
        None,
    );
    let mut seen = Vec::new();
    for value in 0..3 {
        state.set(value);
        app.advance(Duration::ZERO);
        seen.push(texts(&app.document()["root"]));
    }
    assert_eq!(seen, ["onecf0", "twothreem1abt", "twothreem2m3xycf2"]);
}

/// A child `c && x` is `x` or nothing whatever `x` is, as TSX renders it, following a signal.
#[test]
fn a_child_and_of_anything_follows_a_signal() {
    let (show, count, always) = (signal(true), signal(3), true);
    let mut app = Headless::new(
        move || view! { <div>{move || show.get() && "Loading"}{move || show.get() && count.get()}{always && count}</div> },
        None,
    );
    assert_eq!(texts(&app.document()["root"]), "Loading33");
    show.set(false);
    count.set(4);
    app.advance(Duration::ZERO);
    assert_eq!(texts(&app.document()["root"]), "4");
}

/// Markup a prop shows in every gap (Breadcrumb's `separator`) is built for each in any form an
/// expression gives it, as a bare element is.
#[test]
fn markup_in_any_form_shows_in_every_gap() {
    let rtl = signal(false);
    let shown = true;
    let mut app = Headless::new(
        move || {
            view! {
                <div>
                    <Breadcrumb items={[{ label: "A" }, { label: "B" }, { label: "C" }]} separator={(<Text>"/"</Text>)}/>
                    <Breadcrumb items={[{ label: "D" }, { label: "E" }, { label: "F" }]} separator={rtl.get() ? <Text>"<"</Text> : <Text>">"</Text>}/>
                    <Breadcrumb items={[{ label: "G" }, { label: "H" }, { label: "I" }]} separator={shown && <Text>"|"</Text>}/>
                </div>
            }
        },
        None,
    );
    assert_eq!(texts(&app.document()["root"]), "A/B/CD>E>FG|H|I");
}

/// A child ternary's arms of two types, as TSX takes either, follow a signal; markup in
/// `vec![..]` is markup.
#[test]
fn arms_of_two_types_follow_a_signal() {
    let (on, count) = (signal(true), 7_u64);
    let mut app = Headless::new(
        move || view! { <div>{move || on.get() ? "yes" : 0}{move || on.get() ? count : "none"}{move || on.get() ? 1.5 : false}{vec![<b>"v"</b>, <i>"w"</i>]}</div> },
        None,
    );
    assert_eq!(texts(&app.document()["root"]), "yes71.5vw");
    on.set(false);
    app.advance(Duration::ZERO);
    assert_eq!(texts(&app.document()["root"]), "0nonevw");
}
