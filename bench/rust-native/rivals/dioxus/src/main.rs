//! bench/rust-native's scenes in Dioxus Native (the screen and the measures:
//! ../../harness/src/meter/scenes.rs). SCENE=counter|list|update|keyed. Not here: `virtual`
//! (Dioxus Native has no virtual list) and the frame count (no hook into Blitz's frames).
#![windows_subsystem = "windows"]
use dioxus::prelude::*;

const ROWS: u32 = 2000;
const APPENDED: u32 = 1000;
const ROW: &str = "height: 36px; flex-shrink: 0; display: flex; align-items: center; gap: 12px;";
const BUTTON: &str = "position: absolute; top: 8px; width: 120px; height: 32px;";

fn main() {
    use dioxus::native::{Config, LogicalSize, WindowAttributes};
    let window = WindowAttributes::default().with_title("bench").with_inner_size(LogicalSize::new(1024.0, 760.0));
    dioxus::LaunchBuilder::new().with_cfg(Config::default().with_window_attributes(window)).launch(app);
}

fn app() -> Element {
    let scene = use_hook(|| std::env::var("SCENE").unwrap_or_default());
    match scene.as_str() {
        "list" => rsx! { List { update: false } },
        "update" => rsx! { List { update: true } },
        "keyed" => rsx! { Keyed {} },
        "virtual" => rsx! { Page { top: rsx! { Marker { color: "#ff00ff" } }, span { "no virtual list in Dioxus Native" } } },
        _ => rsx! { Counter {} },
    }
}

/// The window's page: the top bar (marker and buttons), then the scene's content.
#[component]
fn Page(top: Element, children: Element) -> Element {
    rsx! {
        style { "html, body {{ margin: 0; height: 100%; }}" }
        div { style: "height: 100vh; display: flex; flex-direction: column; background: #fff; font-family: system-ui, sans-serif; font-size: 14px;",
            div { style: "height: 48px; flex-shrink: 0; position: relative;", {top} }
            {children}
        }
    }
}

#[component]
fn Marker(color: &'static str) -> Element {
    rsx! { div { style: "position: absolute; left: 0; top: 0; width: 48px; height: 48px; background: {color};" } }
}

#[component]
fn Counter() -> Element {
    let mut count = use_signal(|| 0u32);
    rsx! {
        Page { top: rsx! { Marker { color: "#ff00ff" } button { style: "{BUTTON} left: 64px;", onclick: move |_| count += 1, "Increment" } },
            div { style: ROW, span { "Count: {count}" } }
        }
    }
}

/// SCENE=list and update: 2,000 rows; with `update`, Update changes `tick`, which only row 1 reads.
#[component]
fn List(update: bool) -> Element {
    let mut tick = use_signal(|| 0u32);
    rsx! {
        Page { top: rsx! { Marker { color: "#ff00ff" } button { style: "{BUTTON} left: 64px;", onclick: move |_| tick += 1, "Update" } },
            div { style: "flex: 1; min-height: 0; overflow: auto;",
                for i in 0..ROWS {
                    if i == 1 && update {
                        TickRow { key: "{i}", tick }
                    } else {
                        div { key: "{i}", style: ROW, span { style: "flex: 1;", "Record {i}: native layout and text" } button { "Open" } }
                    }
                }
            }
        }
    }
}

/// Row 1 of SCENE=update: the one component that reads `tick`, so the one that renders again.
#[component]
fn TickRow(tick: Signal<u32>) -> Element {
    let text = match tick() {
        0 => "Record 1: native layout and text".to_string(),
        t => format!("Record 1: native layout and text {t}"),
    };
    rsx! { div { style: ROW, span { style: "flex: 1;", "{text}" } button { "Open" } } }
}

/// SCENE=keyed: a keyed list; each operation flips the marker in the same update.
#[component]
fn Keyed() -> Element {
    let mut tick = use_signal(|| 0u32);
    let mut next = use_signal(|| ROWS);
    let mut rows = use_signal(|| (0..ROWS).collect::<Vec<u32>>());
    let mut take = move |count: u32| {
        let first = *next.peek();
        next.set(first + count);
        first..first + count
    };
    let color = match tick() {
        0 => "#ff00ff",
        t if t % 2 == 1 => "#00ff00",
        _ => "#0000ff",
    };
    rsx! {
        Page {
            top: rsx! {
                Marker { color }
                button { style: "{BUTTON} left: 64px;", onclick: move |_| { rows.set(take(ROWS).collect()); tick += 1; }, "Replace" }
                button { style: "{BUTTON} left: 192px;", onclick: move |_| { rows.write().reverse(); tick += 1; }, "Reverse" }
                button { style: "{BUTTON} left: 320px;", onclick: move |_| { let more = take(APPENDED); rows.write().extend(more); tick += 1; }, "Append" }
            },
            div { style: "flex: 1; min-height: 0; overflow: auto;",
                for id in rows.read().iter().copied() {
                    div { key: "{id}", style: ROW, span { style: "flex: 1;", "Record {id}: native layout and text" } button { "Open" } }
                }
            }
        }
    }
}
